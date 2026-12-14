//! Dedicated transfer ledger. The browser profile's library never contains
//! range validators, part paths or partially transferred byte content.
use super::{
    Binding, Destination, Entry, Error, Path, PathBuf, Phase, Request, Result, Rule, Scope, files,
    http_url,
};
use crate::model::hash;
use rusqlite::{Connection, params};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    time::Duration,
};
use tokio::sync::watch;

pub(super) struct Run {
    pub token: u64,
    pub stop: watch::Sender<bool>,
}

pub(super) struct State {
    pub changes: u64,
    pub claim_version: u64,
    pub pending_claims: usize,
    pub claims: BTreeMap<u64, (Scope, Phase, String)>,
    pub native: HashMap<Scope, HashSet<[u8; 32]>>,
    pub db: Connection,
    pub jobs: BTreeMap<u64, Entry>,
    pub bindings: HashMap<u64, Binding>,
    pub revoked: HashSet<Scope>,
    pub active: HashMap<u64, Run>,
    pub handed_off: HashSet<(Scope, String)>,
    pub dispatches: HashMap<(Scope, String), super::Dispatch>,
    pub next_dispatch: u64,
    pub concurrency: usize,
    pub closing: bool,
    pub locked: bool,
    pub token: u64,
    pub next: u64,
    pub parts: PathBuf,
    _lock: fs::File,
    _lease: crate::local_path::DirectoryLease,
}

fn connect(path: &Path) -> Result<Connection> {
    let exists = crate::local_path::sqlite_family(path)?;
    if exists && (!files::plain(path)?.is_file() || path.metadata()?.len() < 100) {
        return Err(Error::Damaged);
    }
    if !exists {
        let temp = tempfile::NamedTempFile::new_in(path.parent().ok_or(Error::Denied)?)?;
        let db = crate::store::open_file(temp.path(), true)?;
        db.execute_batch("BEGIN IMMEDIATE;
            PRAGMA application_id=0x5A485451;
            PRAGMA user_version=1;
            CREATE TABLE jobs(id INTEGER PRIMARY KEY,payload TEXT NOT NULL,sha256 TEXT NOT NULL) STRICT;
            CREATE TABLE paths(workspace INTEGER NOT NULL,environment INTEGER NOT NULL,
                rule TEXT NOT NULL,directory TEXT NOT NULL,PRIMARY KEY(workspace,environment,rule)) STRICT,WITHOUT ROWID;
            CREATE TABLE counter(singleton INTEGER PRIMARY KEY CHECK(singleton=1),next INTEGER NOT NULL) STRICT;
            INSERT INTO counter VALUES(1,1);
            COMMIT;")?;
        crate::store::check_sqlite(&db)?;
        drop(db);
        temp.as_file().sync_all()?;
        temp.persist_noclobber(path)
            .map_err(|e| Error::Io(e.error))?;
    }
    let db = crate::store::open_file(path, true)?;
    db.busy_timeout(Duration::from_millis(250))?;
    db.execute_batch("PRAGMA secure_delete=ON;PRAGMA synchronous=FULL;")?;
    let version = db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?;
    if version > 1 {
        return Err(Error::Future);
    }
    if version != 1
        || db.query_row("PRAGMA application_id", [], |r| r.get::<_, i64>(0))? != 0x5A485451
    {
        return Err(Error::Damaged);
    }
    crate::store::check_sqlite(&db)?;
    db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=128;")?;
    Ok(db)
}
fn validate(e: &Entry, id: u64) -> Result<()> {
    let j = &e.job;
    if id == 0
        || j.id != id
        || j.scope != e.request.scope
        || (j.tab, j.document) != (e.request.tab, e.request.document)
        || j.url != e.request.url
        || e.request.organize != super::Organize::Flat
        || j.parts.len() > 8
        || j.path.parent() != Some(e.request.directory.as_path())
        || j.path.file_name() != Some(j.name.as_ref())
        || !j.path.is_absolute()
        || e.generation == 0
        || (!j.sha256.is_empty()
            && (j.sha256.len() != 64 || !j.sha256.bytes().all(|b| b.is_ascii_hexdigit())))
        || (j.phase == Phase::Completed && (j.sha256.is_empty() || j.total != Some(j.received)))
    {
        return Err(Error::Damaged);
    }
    files::check_name(&j.name)?;
    if let Some(old) = &j.recovery_from {
        if j.phase != Phase::Completed
            || !old.is_absolute()
            || old.parent().is_none()
            || j.path.parent() != old.parent().map(|p| p.join("智浏览器已移除")).as_deref()
        {
            return Err(Error::Damaged);
        }
        files::check_name(
            old.file_name()
                .and_then(|v| v.to_str())
                .ok_or(Error::Damaged)?,
        )?;
    }
    e.request.validate()?;
    let mut offset = 0;
    let mut received = 0u64;
    for (i, p) in j.parts.iter().enumerate() {
        if p.index != i
            || p.start != offset
            || p.end.is_some_and(|end| {
                end < offset || end > e.request.ceiling() || p.written > end - offset
            })
            || (p.end.is_none() && j.parts.len() > 1)
            || p.sha256.len() != 64
            || !p.sha256.bytes().all(|b| b.is_ascii_hexdigit())
            || p.written > e.request.ceiling()
        {
            return Err(Error::Damaged);
        }
        offset = p.end.unwrap_or_default();
        received = received.checked_add(p.written).ok_or(Error::Damaged)?;
    }
    if j.received != received
        || j.total
            .is_some_and(|n| n < received || n > e.request.ceiling())
    {
        return Err(Error::Damaged);
    }
    Ok(())
}

impl State {
    pub fn open(profile: &Path) -> Result<Self> {
        crate::local_path::active_profile(profile)?;
        let base = profile.join("transfers");
        let _base = crate::local_path::create_directory(&base)?;
        crate::local_path::active_profile(profile)?;
        files::directory(&base)?;
        let lock_path = base.join("owner.lock");
        crate::local_path::check(&lock_path)?;
        if lock_path.try_exists()? && !files::plain(&lock_path)?.is_file() {
            return Err(Error::Denied);
        }
        let lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock_path)?;
        lock.try_lock().map_err(|_| Error::Busy)?;
        let parts = base.join("parts");
        let lease = crate::local_path::create_directory(&parts)?;
        files::directory(&parts)?;
        let db = connect(&base.join("queue.sqlite3"))?;
        let next = db.query_row("SELECT next FROM counter WHERE singleton=1", [], |r| {
            r.get::<_, u64>(0)
        })?;
        let mut all = BTreeMap::new();
        let mut changed = Vec::new();
        if next == 0 {
            return Err(Error::Damaged);
        }
        let mut budget = 8 * 1024 * 1024u64;
        {
            let mut stmt = db.prepare("SELECT id,payload,sha256 FROM jobs ORDER BY id")?;
            let mut rows = stmt.query([])?;
            while let Some(r) = rows.next()? {
                let id = r.get::<_, u64>(0)?;
                let raw = r.get::<_, String>(1)?;
                if id >= next || hash(&raw) != r.get::<_, String>(2)? {
                    return Err(Error::Damaged);
                }
                let mut e: Entry = serde_json::from_str(&raw)?;
                validate(&e, id)?;
                let j = &mut e.job;
                let original = j.phase;
                if j.phase == Phase::Verifying
                    && !j.sha256.is_empty()
                    && j.total == Some(j.received)
                    && j.received <= budget
                    && {
                        budget -= j.received;
                        files::verify_file(&j.path, &j.sha256, j.received).is_ok()
                    }
                {
                    j.phase = Phase::Completed;
                    j.error.clear();
                    j.speed = 0;
                } else if j.phase.active() || j.phase == Phase::Queued {
                    j.phase = Phase::Paused;
                    j.error = if j.unconfirmed_file() {
                        "文件提交尚未确认，请先核验本地结果。"
                    } else {
                        "浏览器已重启，复核环境后可继续"
                    }
                    .into();
                    j.speed = 0;
                }
                if original != e.job.phase {
                    changed.push(id);
                }
                all.insert(id, e);
            }
        }
        if !changed.is_empty() {
            let tx = db.unchecked_transaction()?;
            for id in &changed {
                Self::write(&tx, &all[id])?;
            }
            tx.commit()?;
            for id in changed {
                if all[&id].job.phase == Phase::Completed {
                    files::discard_parts(&parts, &all[&id]);
                }
            }
        }
        let claims = all
            .iter()
            .filter(|(_, e)| e.job.phase == Phase::Paused)
            .map(|(id, e)| (*id, (e.job.scope, e.job.phase, hash(&e.job.url))))
            .collect();
        let s = Self {
            claims,
            claim_version: 1,
            pending_claims: 0,
            native: HashMap::new(),
            db,
            jobs: all,
            bindings: HashMap::new(),
            revoked: HashSet::new(),
            active: HashMap::new(),
            changes: 1,
            handed_off: HashSet::new(),
            dispatches: HashMap::new(),
            next_dispatch: 1,
            concurrency: 3,
            closing: false,
            locked: false,
            token: 1,
            next,
            parts,
            _lock: lock,
            _lease: lease,
        };
        Ok(s)
    }
    pub fn write(db: &Connection, e: &Entry) -> Result<()> {
        let raw = serde_json::to_string(e)?;
        db.execute("INSERT INTO jobs VALUES(?,?,?) ON CONFLICT(id) DO UPDATE SET payload=excluded.payload,sha256=excluded.sha256",
            params![e.job.id,raw,hash(&raw)])?;
        Ok(())
    }
    pub fn save(&mut self, e: Entry) -> Result<()> {
        Self::write(&self.db, &e)?;
        self.changes = self.changes.wrapping_add(1);
        let id = e.job.id;
        let phase_changed = self
            .jobs
            .get(&id)
            .is_none_or(|v| v.job.phase != e.job.phase);
        self.jobs.insert(id, e);
        if phase_changed {
            self.sync_claim(id);
        }
        Ok(())
    }
    pub fn get(&self, s: Scope, id: u64) -> Result<&Entry> {
        if self.revoked.contains(&s) {
            return Err(Error::Denied);
        }
        self.jobs
            .get(&id)
            .filter(|e| e.job.scope == s)
            .ok_or(Error::Conflict)
    }
    pub fn binding(&self, req: &Request) -> Result<Binding> {
        if self.revoked.contains(&req.scope) || self.closing || self.locked {
            return Err(Error::Denied);
        }
        let bound = self
            .bindings
            .get(&req.scope.environment)
            .ok_or(Error::Denied)?;
        if bound.route == super::Route::Blocked
            || (req.strict && bound.route == super::Route::Direct)
        {
            return Err(Error::Denied);
        }
        Ok(bound.clone())
    }
    pub fn reserve(&self, r: &Request, id: u64) -> Result<PathBuf> {
        files::reserve(&r.directory, &r.name, |p| {
            self.jobs
                .values()
                .any(|e| e.job.id != id && e.job.owns_path(p))
        })
    }
    pub fn destination(&self, s: Scope, url: &str, name: &str) -> Result<Option<Destination>> {
        if self.revoked.contains(&s) {
            return Err(Error::Denied);
        }
        let uri = http_url(url)?;
        let host = uri.host_str().ok_or(Error::Denied)?;
        let extension = Path::new(name)
            .extension()
            .and_then(|v| v.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let rules = [
            Rule::Site(host.into()),
            Rule::Extension(extension),
            Rule::Environment,
        ];
        let mut stmt = self.db.prepare(
            "SELECT directory FROM paths WHERE workspace=? AND environment=? AND rule=?",
        )?;
        for rule in rules {
            let mut rows = stmt.query(params![
                s.workspace,
                s.environment,
                serde_json::to_string(&rule)?
            ])?;
            if let Some(row) = rows.next()? {
                return Ok(Some(Destination {
                    rule,
                    directory: PathBuf::from(row.get::<_, String>(0)?),
                }));
            }
        }
        Ok(None)
    }
    pub fn stop(&self, id: u64) {
        if let Some(run) = self.active.get(&id) {
            let _ = run.stop.send(true);
        }
    }
    pub fn pause_matching(&mut self, matches: impl Fn(Scope) -> bool, reason: &str) -> Result<()> {
        self.pause_jobs(|j| matches(j.scope), reason).map(|_| ())
    }
    pub fn pause_jobs(
        &mut self,
        matches: impl Fn(&super::Job) -> bool,
        reason: &str,
    ) -> Result<usize> {
        let ids = self
            .jobs
            .values()
            .filter(|e| (e.job.phase.active() || e.job.phase == Phase::Queued) && matches(&e.job))
            .map(|e| e.job.id)
            .collect::<Vec<_>>();
        let count = ids.len();
        if count == 0 {
            return Ok(0);
        }
        for id in &ids {
            self.stop(*id);
            let job = &mut self.jobs.get_mut(id).ok_or(Error::Conflict)?.job;
            job.phase = Phase::Paused;
            job.speed = 0;
            job.error = reason.into();
            job.updated_ms = crate::model::now_ms();
            self.sync_claim(*id);
        }
        // Revocation is effective in memory even if the disk has filled up.
        self.changes = self.changes.wrapping_add(1);
        let tx = self.db.unchecked_transaction()?;
        for id in ids {
            Self::write(&tx, &self.jobs[&id])?;
        }
        tx.commit()?;
        Ok(count)
    }
}
