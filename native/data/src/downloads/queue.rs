use super::{
    Binding, Category, Command, Destination, Entry, Error, Job, Path, PathBuf, Phase, Request,
    Result, Route, Rule, Scope, files, http_url,
    state::{Run, State},
    transport::{self, Failure, Pacer},
};
use crate::model::{hash, now_ms};
use rusqlite::params;
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, MutexGuard},
    thread,
    time::Duration,
};
use tokio::{
    sync::{Notify, watch},
    task::JoinSet,
};
mod claims;
pub use claims::DownloadBlocks;

pub(super) struct Shared {
    pub state: Mutex<State>,
    pub wake: Notify,
    pub limiter: Arc<Pacer>,
}
impl Shared {
    pub fn lock(&self) -> Result<MutexGuard<'_, State>> {
        self.state.lock().map_err(|_| Error::Damaged)
    }
}

#[derive(Clone)]
pub(super) struct Work {
    pub shared: Arc<Shared>,
    pub id: u64,
    pub token: u64,
    pub bound: Binding,
}
impl Work {
    pub fn check(&self) -> Result<()> {
        let state = self.shared.lock()?;
        if self.valid(&state) {
            Ok(())
        } else {
            Err(Error::Changed)
        }
    }
    pub fn valid(&self, state: &State) -> bool {
        !state.closing
            && state
                .active
                .get(&self.id)
                .is_some_and(|run| run.token == self.token && !*run.stop.borrow())
            && state.jobs.get(&self.id).is_some_and(|e| {
                e.job.phase.active()
                    && !state.revoked.contains(&e.job.scope)
                    && e.job.revision == self.bound.revision
                    && state.bindings.get(&e.job.scope.environment) == Some(&self.bound)
            })
    }
    pub fn entry(&self) -> Result<Entry> {
        let state = self.shared.lock()?;
        if !self.valid(&state) {
            return Err(Error::Changed);
        }
        Ok(state.jobs[&self.id].clone())
    }
    pub fn update(&self, f: impl FnOnce(&mut Entry) -> Result<()>) -> Result<()> {
        let mut state = self.shared.lock()?;
        if !self.valid(&state) {
            return Err(Error::Changed);
        }
        let mut e = state.jobs[&self.id].clone();
        f(&mut e)?;
        e.job.updated_ms = now_ms();
        state.save(e)
    }
}
struct Driver {
    shared: Arc<Shared>,
    thread: Option<thread::JoinHandle<()>>,
}
impl Drop for Driver {
    fn drop(&mut self) {
        if let Ok(mut state) = self.shared.lock() {
            state.closing = true;
            for a in state.active.values() {
                let _ = a.stop.send(true);
            }
            let _ = state.pause_matching(|_| true, "退出已暂停，请复核网络策略后继续");
        }
        self.shared.wake.notify_one();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[derive(Clone)]
pub struct Queue {
    driver: Arc<Driver>,
}
#[derive(Default, Debug, PartialEq, Eq)]
pub struct QueueDelta {
    pub stamp: u64,
    pub changed: bool,
    pub completed: Vec<(u64, String)>,
}
/// A user-confirmed, already completed file. The hold denies concurrent
/// Windows writers and deletion. The UI consumes this handle once or drops
/// it on timeout, navigation or leaving the review screen.
pub struct VerifiedDownload {
    job: Job,
    _hold: std::fs::File,
    _lease: crate::local_path::DirectoryLease,
}
impl VerifiedDownload {
    pub fn path(&self) -> &Path {
        &self.job.path
    }
    pub fn current(&self, queue: &Queue, owner: Scope, id: u64) -> Result<()> {
        if owner != self.job.scope || id != self.job.id {
            return Err(Error::Denied);
        }
        let state = queue
            .driver
            .shared
            .state
            .try_lock()
            .map_err(|_| Error::Busy)?;
        if state.closing || state.locked || state.get(owner, id)?.job != self.job {
            return Err(Error::Changed);
        }
        Ok(())
    }
}
impl Queue {
    pub(super) fn binding(&self, r: &Request) -> Result<Binding> {
        self.with_binding(r, false, Ok)
    }
    pub(super) fn with_binding<T>(
        &self,
        r: &Request,
        reserve: bool,
        run: impl FnOnce(Binding) -> Result<T>,
    ) -> Result<T> {
        let mut state = self.driver.shared.lock()?;
        let key = (r.scope, hash(&r.url));
        if state.native_blocks(r.scope, &r.url)
            || state.handed_off.contains(&key)
            || state
                .jobs
                .values()
                .any(|e| e.job.scope == r.scope && e.job.url == r.url && !e.job.phase.finished())
        {
            return Err(Error::Conflict);
        }
        if reserve
            && state
                .handed_off
                .iter()
                .filter(|(scope, _)| *scope == r.scope)
                .count()
                >= 128
        {
            return Err(Error::Invalid("请先核对并移除部分外部交接记录"));
        }
        let result = run(state.binding(r)?)?;
        if reserve {
            state.handed_off.insert(key);
            state.touch_claims();
        }
        Ok(result)
    }
    /// Acknowledges an external dispatch. Does not cancel the external process.
    pub fn forget_handoff(&self, scope: Scope, url: &str) -> Result<bool> {
        let mut state = self.driver.shared.lock()?;
        let key = (scope, hash(url));
        state.dispatches.remove(&key);
        let removed = state.handed_off.remove(&key);
        if removed {
            state.touch_claims();
        }
        Ok(removed)
    }
    pub(super) fn add_dispatch(&self, req: &Request, event: &super::Handoff) -> Result<()> {
        let mut state = self.driver.shared.lock()?;
        let key = (req.scope, hash(&req.url));
        if !state.handed_off.contains(&key) {
            return Ok(());
        }
        let host = http_url(&req.url)?
            .host_str()
            .ok_or(Error::Denied)?
            .to_owned();
        let ticket = state.next_dispatch;
        state.next_dispatch = ticket.checked_add(1).ok_or(Error::Damaged)?;
        let record = super::Dispatch {
            ticket,
            host,
            name: req.name.clone(),
            pid: event.pid,
            downloader: event.downloader,
            exit_code: event.exit_code,
            created_ms: now_ms(),
        };
        state.dispatches.insert(key, record);
        Ok(())
    }
    pub fn dispatches(&self, s: Scope) -> Option<Vec<super::Dispatch>> {
        let state = self.driver.shared.state.try_lock().ok()?;
        if state.revoked.contains(&s) {
            return None;
        }
        let mut out = state
            .dispatches
            .iter()
            .filter(|((scope, _), _)| *scope == s)
            .map(|(_, v)| v.clone())
            .collect::<Vec<_>>();
        out.sort_unstable_by_key(|d| std::cmp::Reverse(d.ticket));
        Some(out)
    }
    pub fn acknowledge_dispatch(&self, s: Scope, ticket: u64) -> Result<()> {
        let mut state = self.driver.shared.lock()?;
        if state.revoked.contains(&s) {
            return Err(Error::Denied);
        }
        let key = state
            .dispatches
            .iter()
            .find(|((scope, _), v)| *scope == s && v.ticket == ticket)
            .map(|(key, _)| key.clone())
            .ok_or(Error::Conflict)?;
        state.dispatches.remove(&key);
        state.handed_off.remove(&key);
        state.touch_claims();
        Ok(())
    }
    pub fn open(profile: impl AsRef<Path>) -> Result<Self> {
        let shared = Arc::new(Shared {
            state: Mutex::new(State::open(profile.as_ref())?),
            wake: Notify::new(),
            limiter: Arc::new(Pacer::new(0)),
        });
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("zhi-download-worker")
            .enable_all()
            .build()?;
        let clone = shared.clone();
        let thread = thread::Builder::new()
            .name("zhi-download-queue".into())
            .spawn(move || {
                runtime.block_on(schedule(clone));
                runtime.shutdown_timeout(Duration::from_secs(3));
            })?;
        Ok(Self {
            driver: Arc::new(Driver {
                shared,
                thread: Some(thread),
            }),
        })
    }

    /// Freeze the affected jobs on every binding change. A stale route update
    /// cannot re-enable transfers. Resume is an explicit new authorization.
    pub fn bind(&self, environment: u64, revision: u64, route: Route) -> Result<()> {
        let validation = route.check();
        let shared = &self.driver.shared;
        let mut state = shared.lock()?;
        let bound = Binding {
            revision,
            route: if validation.is_err() {
                Route::Blocked
            } else {
                route
            },
        };
        if let Some(old) = state.bindings.get(&environment) {
            if old == &bound {
                return validation;
            }
            if revision < old.revision
                || (revision == old.revision
                    && old.route != Route::Blocked
                    && bound.route != Route::Blocked)
            {
                return Err(Error::Conflict);
            }
        }
        state.bindings.insert(environment, bound);
        state.changes = state.changes.wrapping_add(1);
        let result = state.pause_matching(
            |s| s.environment == environment,
            "线路已更换，复核任务来源后可继续",
        );
        shared.wake.notify_one();
        result?;
        validation
    }
    /// Losing a workspace does not revoke other owners of the same route.
    /// A later grant never restarts previously paused traffic.
    pub fn set_scope_accessible(&self, scope: Scope, enabled: bool) -> Result<()> {
        let shared = &self.driver.shared;
        let mut s = shared.lock()?;
        if enabled {
            if s.revoked.remove(&scope) {
                s.changes = s.changes.wrapping_add(1);
                s.touch_claims();
            }
            return Ok(());
        }
        s.native.remove(&scope);
        if s.revoked.insert(scope) {
            s.changes = s.changes.wrapping_add(1);
            s.touch_claims();
        }
        let result = s.pause_matching(|owner| owner == scope, "工作区已关闭，等待原身份复核");
        shared.wake.notify_one();
        result
    }
    pub fn owners(&self) -> Result<HashSet<Scope>> {
        let s = self.driver.shared.lock()?;
        Ok(s.jobs
            .values()
            .map(|e| e.job.scope)
            .filter(|scope| !s.revoked.contains(scope))
            .collect())
    }
    /// A lightweight tray counter. Do not stall window updates behind a
    /// pending disk transaction. Paused jobs and external receipts are idle.
    pub fn pending_count(&self) -> Option<usize> {
        let state = self.driver.shared.state.try_lock().ok()?;
        Some(state.pending_claims)
    }
    /// Explicit all-scope user action. Revoke the workers before committing
    /// their paused state. Existing partial files and route bindings survive.
    pub fn pause_all(&self) -> Result<usize> {
        let shared = &self.driver.shared;
        let mut state = shared.lock()?;
        let result = state.pause_jobs(|_| true, "全部任务已暂停，可在原环境逐项继续");
        shared.wake.notify_one();
        result
    }
    /// Freeze admission and inspect active workers in one critical section.
    /// The callback must only inspect the host's current route snapshot.
    /// A second lock (e.g. sleep after lock) always tightens the policy.
    pub fn session_lock(&self, allow: impl Fn(&Job, &Route) -> bool) -> Result<HashSet<u64>> {
        let shared = &self.driver.shared;
        let mut state = shared.lock()?;
        let mut retained = HashSet::new();
        let mut envs = HashSet::new();
        for (&id, run) in &state.active {
            let Some(entry) = state.jobs.get(&id) else {
                continue;
            };
            let job = &entry.job;
            if !job.phase.active()
                || *run.stop.borrow()
                || !entry.request.public
                || entry.request.private
            {
                continue;
            }
            let Ok(bound) = state.binding(&entry.request) else {
                continue;
            };
            if job.revision == bound.revision && allow(job, &bound.route) {
                retained.insert(id);
                envs.insert(job.scope.environment);
            }
        }
        state.locked = true;
        if let Err(e) = state.pause_jobs(
            |j| !retained.contains(&j.id),
            "系统会话暂停，恢复后请在原身份继续",
        ) {
            // Revocation precedes persistence even on disk failure.
            let _ = state.pause_jobs(|_| true, "系统会话已暂停");
            shared.wake.notify_one();
            return Err(e);
        }
        shared.wake.notify_one();
        Ok(envs)
    }
    /// A previously verified route cannot authorize fresh traffic on wake.
    /// Resume requires a fresh binding and an explicit command.
    pub fn session_unlock(&self) -> Result<()> {
        let shared = &self.driver.shared;
        let mut state = shared.lock()?;
        if !state.locked {
            return Ok(());
        }
        let result = state.pause_jobs(|_| true, "会话已恢复，请核对当前线路后继续");
        state.bindings.clear();
        state.locked = false;
        shared.wake.notify_one();
        result.map(|_| ())
    }
    pub fn limits(&self, concurrency: usize, bytes_per_sec: u64) -> Result<()> {
        if !(1..=12).contains(&concurrency) {
            return Err(Error::Invalid("并发数量需为 1 至 12"));
        }
        let shared = &self.driver.shared;
        let mut state = shared.lock()?;
        state.concurrency = concurrency;
        shared.limiter.set(bytes_per_sec)?;
        shared.wake.notify_one();
        Ok(())
    }

    pub fn remember(&self, scope: Scope, rule: Rule, directory: Option<&Path>) -> Result<()> {
        let state = self.driver.shared.lock()?;
        if state.revoked.contains(&scope) {
            return Err(Error::Denied);
        }
        let rule = match rule {
            Rule::Extension(v) => {
                let ext = v.trim_start_matches('.').to_ascii_lowercase();
                if ext.len() > 20
                    || ext.is_empty()
                    || !ext.chars().all(|c| c.is_ascii_alphanumeric())
                {
                    return Err(Error::Invalid("分类扩展名"));
                }
                Rule::Extension(ext)
            }
            Rule::Site(v) => {
                let parsed = http_url(&format!("https://{v}/"))?;
                if parsed.path() != "/" || parsed.query().is_some() || parsed.port().is_some() {
                    return Err(Error::Invalid("站点域名"));
                }
                Rule::Site(parsed.host_str().ok_or(Error::Denied)?.into())
            }
            Rule::Environment => rule,
        };
        let key = serde_json::to_string(&rule)?;
        if let Some(dir) = directory {
            files::directory(dir)?;
            let path = dir.to_str().ok_or(Error::Invalid("下载目录"))?;
            state.db.execute(
                "INSERT OR REPLACE INTO paths VALUES(?,?,?,?)",
                params![scope.workspace, scope.environment, key, path],
            )?;
        } else {
            state.db.execute(
                "DELETE FROM paths WHERE workspace=? AND environment=? AND rule=?",
                params![scope.workspace, scope.environment, key],
            )?;
        }
        Ok(())
    }
    pub fn destination(&self, scope: Scope, url: &str, name: &str) -> Result<Option<Destination>> {
        self.driver.shared.lock()?.destination(scope, url, name)
    }
    pub fn defaults(&self, scope: Scope) -> Result<super::Defaults> {
        let state = self.driver.shared.lock()?;
        if state.revoked.contains(&scope) {
            return Err(Error::Denied);
        }
        super::preset::read(&state.db, scope)
    }
    pub fn set_defaults(
        &self,
        scope: Scope,
        expected: super::Defaults,
        next: super::Defaults,
    ) -> Result<()> {
        let mut state = self.driver.shared.lock()?;
        if state.revoked.contains(&scope) {
            return Err(Error::Denied);
        }
        super::preset::save(&mut state.db, scope, expected, next)
    }
    pub fn remembered(&self, scope: Scope) -> Result<Vec<Destination>> {
        let state = self.driver.shared.lock()?;
        if state.revoked.contains(&scope) {
            return Err(Error::Denied);
        }
        super::preset::destinations(&state.db, scope)
    }
    pub fn remove_remembered(&self, scope: Scope, expected: &[Destination]) -> Result<()> {
        let mut state = self.driver.shared.lock()?;
        if state.revoked.contains(&scope) {
            return Err(Error::Denied);
        }
        super::preset::clear(&mut state.db, scope, expected)
    }
    pub fn enqueue(&self, request: Request) -> Result<u64> {
        Ok(self.enqueue_all(vec![request])?[0])
    }
    pub fn enqueue_all(&self, requests: Vec<Request>) -> Result<Vec<u64>> {
        self.enqueue_approved(requests, None)
    }
    /// Check the line shown to the user inside the same lock as admission.
    pub fn enqueue_approved(
        &self,
        requests: Vec<Request>,
        revision: Option<u64>,
    ) -> Result<Vec<u64>> {
        if requests.is_empty() || requests.len() > 512 {
            return Err(Error::Invalid("一次请选择 1 至 512 个下载"));
        }
        let shared = &self.driver.shared;
        let mut s = shared.lock()?;
        let mut rows: Vec<Entry> = Vec::with_capacity(requests.len());
        let mut ids = Vec::new();
        let mut next = s.next;
        for mut r in requests {
            r.validate()?;
            let binding = s.binding(&r)?;
            if revision.is_some_and(|v| binding.revision != v) {
                return Err(Error::Conflict);
            }
            if s.native_blocks(r.scope, &r.url)
                || s.handed_off.contains(&(r.scope, hash(&r.url)))
                || s.jobs.values().chain(rows.iter()).any(|e| {
                    e.job.scope == r.scope && e.job.url == r.url && !e.job.phase.finished()
                })
            {
                return Err(Error::Conflict);
            }
            if r.directory.as_os_str().is_empty() {
                r.directory = s
                    .destination(r.scope, &r.url, &r.name)?
                    .ok_or(Error::Invalid("请选择保存目录"))?
                    .directory;
            }
            r.prepare_folder()?;
            let path = files::reserve(&r.directory, &r.name, |p| {
                s.jobs
                    .values()
                    .chain(rows.iter())
                    .any(|e| e.job.owns_path(p))
            })?;
            let name = path
                .file_name()
                .ok_or(Error::Denied)?
                .to_string_lossy()
                .into_owned();
            let now = now_ms();
            let job = Job {
                id: next,
                scope: r.scope,
                tab: r.tab,
                document: r.document,
                revision: binding.revision,
                url: r.url.clone(),
                category: Category::classify("", &name),
                name,
                path,
                priority: r.priority,
                created_ms: now,
                updated_ms: now,
                ..Default::default()
            };
            rows.push(Entry {
                job,
                request: r,
                etag: String::new(),
                generation: 1,
            });
            ids.push(next);
            next = next.checked_add(1).ok_or(Error::Damaged)?;
        }
        let tx = s.db.transaction()?;
        for row in &rows {
            State::write(&tx, row)?
        }
        tx.execute("UPDATE counter SET next=? WHERE singleton=1", [next])?;
        tx.commit()?;
        for row in rows {
            let id = row.job.id;
            s.jobs.insert(id, row);
            s.sync_claim(id);
        }
        s.next = next;
        s.changes = s.changes.wrapping_add(1);
        shared.wake.notify_one();
        Ok(ids)
    }

    /// Skip a frame rather than block the UI on durability or file I/O.
    pub fn snapshot(&self, scope: Scope, seen: u64) -> Option<(u64, Vec<Job>)> {
        let state = self.driver.shared.state.try_lock().ok()?;
        if state.changes == seen || state.revoked.contains(&scope) {
            return None;
        }
        Some((
            state.changes,
            state
                .jobs
                .values()
                .rev()
                .filter(|e| e.job.scope == scope)
                .map(|e| e.job.clone())
                .collect(),
        ))
    }
    /// Update a previous newest-first view, cloning only changed rows.
    /// Skip one frame if the ledger is busy.
    pub fn refresh(&self, scope: Scope, seen: u64, rows: &mut Vec<Job>) -> Option<QueueDelta> {
        use std::ops::Bound::{Excluded, Unbounded};
        let state = self.driver.shared.state.try_lock().ok()?;
        if state.changes == seen {
            return None;
        }
        let mut delta = QueueDelta {
            stamp: state.changes,
            ..Default::default()
        };
        if state.revoked.contains(&scope) {
            delta.changed = !rows.is_empty();
            rows.clear();
            return Some(delta);
        }
        if seen == 0
            || rows.iter().any(|r| r.scope != scope)
            || !rows.windows(2).all(|r| r[0].id > r[1].id)
        {
            rows.clear();
            delta.changed = true;
        }
        let before = rows.first().map(|r| r.id).unwrap_or(0);
        rows.retain_mut(|row| {
            let Some(current) = state
                .jobs
                .get(&row.id)
                .map(|e| &e.job)
                .filter(|j| j.scope == scope)
            else {
                delta.changed = true;
                return false;
            };
            if *row != *current {
                if row.phase != Phase::Completed && current.phase == Phase::Completed {
                    delta.completed.push((current.id, current.name.clone()));
                }
                row.clone_from(current);
                delta.changed = true;
            }
            true
        });
        let mut added = Vec::new();
        for (_, e) in state.jobs.range((Excluded(before), Unbounded)).rev() {
            if e.job.scope != scope {
                continue;
            }
            if seen != 0 && e.job.phase == Phase::Completed {
                delta.completed.push((e.job.id, e.job.name.clone()));
            }
            added.push(e.job.clone());
        }
        if !added.is_empty() {
            rows.splice(0..0, added);
            delta.changed = true;
        }
        Some(delta)
    }
    pub fn list(&self, scope: Scope) -> Result<Vec<Job>> {
        let state = self.driver.shared.lock()?;
        if state.revoked.contains(&scope) {
            return Err(Error::Denied);
        }
        Ok(state
            .jobs
            .values()
            .rev()
            .filter(|e| e.job.scope == scope)
            .map(|e| e.job.clone())
            .collect())
    }
    pub fn get(&self, scope: Scope, id: u64) -> Result<Job> {
        Ok(self.driver.shared.lock()?.get(scope, id)?.job.clone())
    }
    pub fn command(&self, scope: Scope, id: u64, command: Command) -> Result<()> {
        self.batch(scope, &[id], command)
    }
    pub fn batch(&self, scope: Scope, ids: &[u64], command: Command) -> Result<()> {
        self.batch_approved(scope, ids, command, None)
    }
    pub fn batch_approved(
        &self,
        scope: Scope,
        ids: &[u64],
        command: Command,
        revision: Option<u64>,
    ) -> Result<()> {
        if ids.is_empty()
            || ids.len() > 4096
            || ids.iter().copied().collect::<HashSet<_>>().len() != ids.len()
        {
            return Err(Error::Invalid("批量下载编号"));
        }
        let shared = &self.driver.shared;
        let mut s = shared.lock()?;
        let mut entries = Vec::new();
        if matches!(command, Command::Resume | Command::Retry | Command::Restart)
            && revision.is_some_and(|v| {
                s.bindings
                    .get(&scope.environment)
                    .is_none_or(|b| b.revision != v)
            })
        {
            return Err(Error::Conflict);
        }
        for id in ids {
            let mut e = s.get(scope, *id)?.clone();
            let j = &mut e.job;
            let phase = j.phase;
            if matches!(command, Command::Resume | Command::Retry | Command::Restart)
                && (s.native_blocks(scope, &j.url) || s.handed_off.contains(&(scope, hash(&j.url))))
            {
                return Err(Error::Conflict);
            }
            if j.unconfirmed_file() && matches!(command, Command::Resume | Command::Retry) {
                crate::local_path::check(&j.path)?;
                if j.path.try_exists()? {
                    return Err(Error::Invalid("请先核验已写入的本地文件，或确认另起下载"));
                }
            }
            match command {
                Command::Priority(priority) if !phase.finished() => {
                    j.priority = priority;
                    e.request.priority = priority
                }
                Command::Pause if phase.active() || phase == Phase::Queued => {
                    j.phase = Phase::Paused;
                    j.speed = 0;
                    j.error.clear()
                }
                Command::Cancel if !phase.finished() => {
                    j.phase = Phase::Cancelled;
                    j.speed = 0;
                    j.error.clear()
                }
                Command::Forget if !phase.active() && phase != Phase::Queued => {}
                Command::Resume if phase == Phase::Paused => {
                    if j.received > 0 && !j.resumable {
                        return Err(Error::Invalid("服务器未提供稳定版本，请确认重新开始"));
                    }
                    j.revision = s.binding(&e.request)?.revision;
                    files::directory(&e.request.directory)?;
                    j.phase = Phase::Queued;
                    j.error.clear();
                }
                Command::Retry if phase == Phase::Failed => {
                    if j.received > 0 && !j.resumable {
                        return Err(Error::Invalid("已写部分不能安全续传，请确认重新开始"));
                    }
                    j.revision = s.binding(&e.request)?.revision;
                    j.phase = Phase::Queued;
                    j.error.clear();
                }
                Command::Restart
                    if matches!(
                        phase,
                        Phase::Changed | Phase::Failed | Phase::Paused | Phase::Cancelled
                    ) =>
                {
                    j.revision = s.binding(&e.request)?.revision;
                    j.path = s.reserve(&e.request, *id)?;
                    j.name = j
                        .path
                        .file_name()
                        .ok_or(Error::Denied)?
                        .to_string_lossy()
                        .into_owned();
                    j.received = 0;
                    j.speed = 0;
                    j.total = None;
                    j.resumable = false;
                    j.sha256.clear();
                    j.error.clear();
                    j.parts.clear();
                    j.phase = Phase::Queued;
                    e.generation = e.generation.checked_add(1).ok_or(Error::Damaged)?;
                    e.etag.clear();
                }
                _ => return Err(Error::Conflict),
            }
            j.updated_ms = now_ms();
            entries.push(e);
        }
        let tx = s.db.transaction()?;
        for entry in &entries {
            if command == Command::Forget {
                tx.execute("DELETE FROM jobs WHERE id=?", [entry.job.id])?;
            } else {
                State::write(&tx, entry)?
            }
        }
        tx.commit()?;
        for entry in entries {
            let id = entry.job.id;
            if !matches!(command, Command::Priority(_)) {
                s.stop(id)
            }
            if matches!(command, Command::Forget | Command::Restart) {
                files::discard_parts(&s.parts, &s.jobs[&id]);
            }
            if command == Command::Forget {
                s.jobs.remove(&id);
            } else {
                s.jobs.insert(id, entry);
            }
            s.sync_claim(id);
        }
        s.changes = s.changes.wrapping_add(1);
        shared.wake.notify_one();
        Ok(())
    }
    pub fn hold_download(&self, owner: Scope, id: u64, shown: &Path) -> Result<VerifiedDownload> {
        self.hold_file(owner, id, shown, false)
    }
    /// Locating a recycled file is allowed, but preparing to open or drag
    /// the same file must go through hold_download and requires restoration.
    pub fn hold_location(&self, owner: Scope, id: u64, shown: &Path) -> Result<VerifiedDownload> {
        self.hold_file(owner, id, shown, true)
    }
    fn hold_file(
        &self,
        owner: Scope,
        id: u64,
        shown: &Path,
        locate: bool,
    ) -> Result<VerifiedDownload> {
        let job = self.get(owner, id)?;
        if job.phase != Phase::Completed
            || job.path != shown
            || (!locate && job.recovery_from.is_some())
            || job.sha256.is_empty()
        {
            return Err(Error::Changed);
        }
        let lease = crate::local_path::pin_parent(&job.path)?;
        let file = crate::local_path::read_shared(&job.path, true)?;
        files::verify_open(&file, &job.sha256, job.received)?;
        if self.get(owner, id)? != job {
            return Err(Error::Changed);
        }
        Ok(VerifiedDownload {
            job,
            _hold: file,
            _lease: lease,
        })
    }
    pub fn verify_download(&self, scope: Scope, id: u64) -> Result<()> {
        let j = self.get(scope, id)?;
        if (j.phase != Phase::Completed && !j.unconfirmed_file()) || j.sha256.is_empty() {
            return Err(Error::Conflict);
        }
        files::directory(j.path.parent().ok_or(Error::Denied)?)?;
        files::verify_file(&j.path, &j.sha256, j.received)?;
        if j.unconfirmed_file() {
            let mut state = self.driver.shared.lock()?;
            let mut saved = state.get(scope, id)?.clone();
            if saved.job != j {
                return Err(Error::Changed);
            }
            saved.job.phase = Phase::Completed;
            saved.job.error.clear();
            saved.job.updated_ms = now_ms();
            state.save(saved.clone())?;
            files::discard_parts(&state.parts, &saved);
        }
        Ok(())
    }
    /// Move a verified download into a recoverable location on the same
    /// volume. On Windows, move and rollback refer to the verified handle.
    pub fn recycle(&self, scope: Scope, id: u64, shown: &Path, restore: bool) -> Result<PathBuf> {
        let job = self.get(scope, id)?;
        if job.phase != Phase::Completed
            || job.path != shown
            || job.recovery_from.is_some() != restore
        {
            return Err(Error::Changed);
        }
        let _from_parent = crate::local_path::pin_parent(shown)?;
        #[cfg(windows)]
        let held = {
            let file = crate::local_path::move_handle(shown)?;
            files::verify_open(&file, &job.sha256, job.received)?;
            file
        };
        #[cfg(not(windows))]
        self.verify_download(scope, id)?;
        let to = if let Some(old) = &job.recovery_from {
            files::directory(old.parent().ok_or(Error::Denied)?)?;
            files::check_name(
                old.file_name()
                    .and_then(|v| v.to_str())
                    .ok_or(Error::Denied)?,
            )?;
            if shown.parent() != old.parent().map(|p| p.join("智浏览器已移除")).as_deref() {
                return Err(Error::Changed);
            }
            if old.try_exists()? {
                return Err(Error::Conflict);
            }
            old.clone()
        } else {
            let dir = shown.parent().ok_or(Error::Denied)?.join("智浏览器已移除");
            let _created = crate::local_path::create_directory(&dir)?;
            files::reserve(&dir, &job.name, |_| false)?
        };
        let _to_parent = crate::local_path::pin_parent(&to)?;
        let mut state = self.driver.shared.lock()?;
        let old = state.get(scope, id)?.clone();
        if old.job != job
            || state
                .jobs
                .values()
                .any(|v| v.job.id != id && v.job.owns_path(&to))
        {
            return Err(Error::Changed);
        }
        let mut updated = old.clone();
        updated.job.path = to.clone();
        updated.job.name = to
            .file_name()
            .ok_or(Error::Denied)?
            .to_string_lossy()
            .into_owned();
        updated.job.recovery_from = (!restore).then(|| shown.to_path_buf());
        updated.request.directory = to.parent().ok_or(Error::Denied)?.to_owned();
        updated.job.updated_ms = now_ms();
        #[cfg(windows)]
        {
            zhi_winfiles::rename_new(&held, &to)?;
            if let Err(err) = state.save(updated.clone()) {
                if zhi_winfiles::rename_new(&held, shown).is_err() {
                    // Never remove a new file that appeared at the original
                    // name. Keep the last known location visible in-session.
                    updated.job.error = "位置已变更但记录未保存，请在退出前确认文件位置".into();
                    state.jobs.insert(id, updated);
                    state.changes = state.changes.wrapping_add(1);
                    return Err(Error::Invalid(
                        "新位置已保留，原位置被占用，无法回滚。请检查下载详情",
                    ));
                }
                return Err(err);
            }
        }
        #[cfg(not(windows))]
        {
            std::fs::hard_link(shown, &to)?;
            if let Err(err) = state.save(updated) {
                let _ = std::fs::remove_file(&to);
                return Err(err);
            }
            if let Err(err) = std::fs::remove_file(shown) {
                state.save(old)?;
                let _ = std::fs::remove_file(&to);
                return Err(err.into());
            }
        }
        Ok(to)
    }
    pub fn relink(&self, scope: Scope, id: u64, new_path: impl AsRef<Path>) -> Result<()> {
        let path = new_path.as_ref();
        let _lease = crate::local_path::pin_parent(path)?;
        files::directory(path.parent().ok_or(Error::Denied)?)?;
        let name = path
            .file_name()
            .and_then(|v| v.to_str())
            .ok_or(Error::Denied)?;
        files::check_name(name)?;
        let job = self.get(scope, id)?;
        if job.phase != Phase::Completed || job.sha256.is_empty() || job.recovery_from.is_some() {
            return Err(Error::Conflict);
        }
        let file = crate::local_path::read_shared(path, true)?;
        files::verify_open(&file, &job.sha256, job.received)?;
        let mut s = self.driver.shared.lock()?;
        let mut e = s.get(scope, id)?.clone();
        if e.job != job
            || s.jobs
                .values()
                .any(|v| v.job.id != id && v.job.owns_path(path))
        {
            return Err(Error::Changed);
        }
        e.job.path = path.to_path_buf();
        e.job.name = name.to_owned();
        e.request.directory = PathBuf::from(path.parent().ok_or(Error::Denied)?);
        s.save(e)
    }
}

fn launch(shared: &Arc<Shared>) -> Result<Vec<(Work, watch::Receiver<bool>)>> {
    let mut s = shared.lock()?;
    let mut ready = Vec::new();
    if s.closing || s.locked {
        return Ok(ready);
    }
    while s.active.len() < s.concurrency {
        let Some(mut e) = s
            .jobs
            .values()
            .filter(|e| e.job.phase == Phase::Queued && !s.active.contains_key(&e.job.id))
            .max_by_key(|e| (e.job.priority, std::cmp::Reverse(e.job.id)))
            .cloned()
        else {
            break;
        };
        if s.native_blocks(e.job.scope, &e.job.url) {
            e.job.phase = Phase::Paused;
            e.job.error = "网页下载已在进行，原队列已暂停".into();
            s.save(e)?;
            continue;
        }
        let Ok(bound) = s.binding(&e.request) else {
            e.job.phase = Phase::Paused;
            e.job.error = "没有经过核对的可用线路".into();
            s.save(e)?;
            continue;
        };
        let id = e.job.id;
        let token = s.token;
        s.token = s.token.checked_add(1).ok_or(Error::Damaged)?;
        e.job.phase = Phase::Running;
        e.job.speed = 0;
        e.job.attempts = e.job.attempts.saturating_add(1);
        e.job.updated_ms = now_ms();
        s.save(e)?;
        let (stop, signal) = watch::channel(false);
        s.active.insert(id, Run { token, stop });
        ready.push((
            Work {
                shared: shared.clone(),
                id,
                token,
                bound,
            },
            signal,
        ));
    }
    Ok(ready)
}

async fn schedule(shared: Arc<Shared>) {
    let mut tasks = JoinSet::new();
    let mut jobs = HashMap::new();
    loop {
        if shared.lock().map_or(true, |s| s.closing) {
            break;
        }
        match launch(&shared) {
            Ok(ready) => {
                for (work, mut stop) in ready {
                    let id = work.id;
                    let handle = tasks.spawn(async move {
                        tokio::select! {biased;
                            _=stop.changed()=>Err(Failure::Stopped),
                            result=transport::transfer(work)=>result
                        }
                    });
                    jobs.insert(handle.id(), id);
                }
            }
            Err(_) => {
                if let Ok(mut s) = shared.lock() {
                    let dropped = s
                        .active
                        .iter()
                        .filter_map(|(id, run)| run.stop.is_closed().then_some(*id))
                        .collect::<HashSet<_>>();
                    s.active.retain(|id, _| !dropped.contains(id));
                    s.changes = s.changes.wrapping_add(1);
                    let mut failed = Vec::new();
                    for e in s
                        .jobs
                        .values_mut()
                        .filter(|e| e.job.phase == Phase::Queued || dropped.contains(&e.job.id))
                    {
                        failed.push(e.job.id);
                        e.job.phase = Phase::Failed;
                        e.job.error = "无法保存下载状态，未启动请求".into()
                    }
                    for id in failed {
                        s.sync_claim(id);
                    }
                }
            }
        }
        tokio::select! {
            _=shared.wake.notified()=>continue,
            Some(done)=tasks.join_next_with_id(),if !tasks.is_empty()=>{
                let (handle,result)=match done{Ok(v)=>v,Err(e)=>(e.id(),Err(Failure::Permanent("下载工作线程意外结束")))};
                let Some(id)=jobs.remove(&handle) else{continue};
                let Ok(mut s)=shared.lock() else{break};
                s.active.remove(&id);
                s.changes=s.changes.wrapping_add(1);
                if let Some(e)=s.jobs.get_mut(&id)&&e.job.phase.active(){
                    let reason=result.err().unwrap_or(Failure::Permanent("下载未确认落盘"));
                    e.job.phase=reason.phase();
                    e.job.error=reason.message();
                    e.job.speed=0;
                    e.job.updated_ms=now_ms();
                    let entry=e.clone();
                    let _=State::write(&s.db,&entry);
                    s.sync_claim(id);
                }
            }
        }
    }
    tasks.shutdown().await;
}
