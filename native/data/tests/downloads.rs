#[path = "support/http.rs"]
mod http;
use http::*;
use std::{fs, net::TcpListener, sync::atomic::Ordering, thread, time::Instant};
use tempfile::tempdir;
use zhi_data::{
    Error, Result,
    downloads::{Category, Command, Filter, Phase, Queue, Resources, Route, Rule},
};

#[test]
fn original_url_claims_are_scoped_in_memory_and_survive_public_pauses() -> Result<()> {
    use sha2::{Digest, Sha256};
    fn snapshot(q: &Queue) -> zhi_data::downloads::DownloadBlocks {
        let start = Instant::now();
        loop {
            if let Some(view) = q.public_download_blocks(0) {
                return view;
            }
            assert!(start.elapsed() < std::time::Duration::from_secs(2));
            thread::sleep(std::time::Duration::from_millis(3));
        }
    }
    let dir = tempdir()?;
    let profile = tempdir()?;
    let server = Server::start(15);
    let other = zhi_data::Scope {
        workspace: S.workspace + 1,
        ..S
    };
    let q = Queue::open(profile.path())?;
    q.bind(S.environment, 1, Route::Direct)?;
    let request = server.request(dir.path(), "public");
    let digest: [u8; 32] = Sha256::digest(request.url.as_bytes()).into();
    let key = format!("{:x}", Sha256::digest(request.url.as_bytes()));
    assert!(q.replace_native(S, &[[0; 32]]).is_err());
    assert_eq!(q.replace_native(S, &[digest, digest])?, 0);
    assert!(matches!(q.enqueue(request.clone()), Err(Error::Conflict)));
    assert!(matches!(
        q.enqueue_all(vec![server.request(dir.path(), "other"), request.clone()]),
        Err(Error::Conflict)
    ));
    assert!(q.list(S)?.is_empty());
    assert_eq!(server.count(), 0);
    assert!(snapshot(&q).by_scope.is_empty());
    q.replace_native(S, &[])?;
    q.replace_native(other, &[digest])?;
    let id = q.enqueue(request)?;
    until(&q, id, |j| j.received > 0);
    let initial = snapshot(&q);
    assert_eq!(initial.by_scope[&S], vec![key.clone()]);
    assert!(!initial.by_scope.contains_key(&other));
    assert!(initial.limited.is_empty());
    assert_eq!(q.replace_native(S, &[digest])?, 1);
    assert_eq!(q.replace_native(S, &[digest])?, 0);
    let paused = q.get(S, id)?;
    assert_eq!(paused.phase, Phase::Paused);
    assert!(paused.received > 0);
    assert!(matches!(
        q.command(S, id, Command::Resume),
        Err(Error::Conflict)
    ));
    let receipt = snapshot(&q);
    assert_eq!(receipt.by_scope, initial.by_scope);
    assert!(q.public_download_blocks(receipt.revision).is_none());
    drop(q);

    // Active native transfers are not reinstated on a new browser launch.
    // Paused public tasks remain bound to the original scope.
    let q = Queue::open(profile.path())?;
    q.bind(S.environment, 2, Route::Direct)?;
    assert_eq!(snapshot(&q).by_scope[&S], vec![key]);
    q.set_scope_accessible(S, false)?;
    assert!(snapshot(&q).by_scope.is_empty());
    q.set_scope_accessible(S, true)?;
    q.command(S, id, Command::Resume)?;
    complete(&q, id);
    assert!(snapshot(&q).by_scope.is_empty());
    Ok(())
}

#[test]
fn interrupted_publication_rechecks_a_local_result_before_resuming() -> Result<()> {
    fn interrupt(profile: &std::path::Path, id: u64) -> Result<()> {
        use sha2::{Digest, Sha256};
        let db = rusqlite::Connection::open(profile.join("transfers/queue.sqlite3"))?;
        let raw: String =
            db.query_row("SELECT payload FROM jobs WHERE id=?", [id], |r| r.get(0))?;
        let mut entry: serde_json::Value = serde_json::from_str(&raw)?;
        entry["job"]["phase"] = "Verifying".into();
        let raw = serde_json::to_string(&entry)?;
        let checksum = format!("{:x}", Sha256::digest(raw.as_bytes()));
        assert_eq!(
            db.execute(
                "UPDATE jobs SET payload=?,sha256=? WHERE id=?",
                rusqlite::params![raw, checksum, id],
            )?,
            1
        );
        Ok(())
    }
    let profile = tempdir()?;
    let dir = tempdir()?;
    let fixture = Server::start(0);
    let q = Queue::open(profile.path())?;
    q.bind(S.environment, 1, Route::Direct)?;
    let id = q.enqueue(fixture.request(dir.path(), "published"))?;
    let job = complete(&q, id);
    drop(q);
    let before = fixture.count();
    interrupt(profile.path(), id)?;
    let q = Queue::open(profile.path())?;
    assert_eq!(q.get(S, id)?.phase, Phase::Completed);
    q.verify_download(S, id)?;
    drop(q);

    // Keep the same length. Recovery must inspect the digest, not just metadata.
    interrupt(profile.path(), id)?;
    let mut other = bytes();
    other[0] ^= 1;
    fs::write(&job.path, &other)?;
    let q = Queue::open(profile.path())?;
    q.bind(S.environment, 2, Route::Direct)?;
    let unresolved = q.get(S, id)?;
    assert_eq!(unresolved.phase, Phase::Paused);
    assert!(unresolved.unconfirmed_file());
    assert!(q.command(S, id, Command::Resume).is_err());
    assert!(q.verify_download(T, id).is_err());
    assert!(matches!(q.verify_download(S, id), Err(Error::Changed)));
    assert_eq!(fs::read(&job.path)?, other);
    fs::write(&job.path, bytes())?;
    q.verify_download(S, id)?;
    assert_eq!(q.get(S, id)?.phase, Phase::Completed);
    drop(q);
    let q = Queue::open(profile.path())?;
    assert_eq!(q.get(S, id)?.phase, Phase::Completed);
    assert_eq!(fixture.count(), before);
    assert_eq!(fs::read_dir(dir.path())?.count(), 1);
    Ok(())
}

#[test]
fn socks5_delegates_dns_to_local_proxy_and_blocks_unapproved_endpoints() -> Result<()> {
    let dir = tempdir()?;
    let profile = tempdir()?;
    let proxy = Server::socks();
    let q = Queue::open(profile.path())?;
    let mut req = proxy.request(dir.path(), "remote-dns");
    req.url = "http://download-fixture.invalid/remote-dns".into();
    req.strict = true;
    for (i, bad) in [
        "socks5://proxy.invalid:1080",
        "socks5://127.0.0.1:0",
        "socks5://127.0.0.1:1080/",
        "socks5://user:secret@127.0.0.1:1080",
        "http://127.0.0.1:01",
    ]
    .into_iter()
    .enumerate()
    {
        assert!(
            q.bind(S.environment, i as u64, Route::Proxy(bad.into()))
                .is_err()
        );
        assert!(q.enqueue(req.clone()).is_err());
    }
    q.bind(
        S.environment,
        10,
        Route::Proxy(format!("socks5://{}", proxy.addr)),
    )?;
    let id = q.enqueue(req)?;
    complete(&q, id);
    assert!(proxy.count() > 0);
    assert_eq!(proxy.data.remote_dns.load(Ordering::SeqCst), proxy.count());
    Ok(())
}

#[test]
fn revoking_one_owner_keeps_shared_route_and_disconnects_old_ui() -> Result<()> {
    fn sample(
        q: &Queue,
        seen: u64,
        rows: &mut Vec<zhi_data::downloads::Job>,
    ) -> zhi_data::downloads::QueueDelta {
        let start = Instant::now();
        loop {
            if let Some(delta) = q.refresh(S, seen, rows) {
                return delta;
            }
            assert!(
                start.elapsed() < std::time::Duration::from_secs(2),
                "monitor stamp did not advance"
            );
            thread::sleep(std::time::Duration::from_millis(3));
        }
    }
    let dir = tempdir()?;
    let profile = tempdir()?;
    let server = Server::start(10);
    let q = Queue::open(profile.path())?;
    let other = zhi_data::Scope {
        workspace: S.workspace + 1,
        ..S
    };
    q.bind(S.environment, 12, Route::Direct)?;
    let first = server.request(dir.path(), "one");
    let mut second = server.request(dir.path(), "two");
    second.scope = other;
    let ids = q.enqueue_all(vec![first.clone(), second])?;
    until(&q, ids[0], |j| j.received > 0);
    let mut rows = vec![];
    let initial = sample(&q, 0, &mut rows);
    assert!(initial.changed);
    assert_eq!(rows.len(), 1);
    q.set_scope_accessible(S, false)?;
    assert!(q.get(S, ids[0]).is_err());
    assert!(q.command(S, ids[0], Command::Resume).is_err());
    assert!(q.enqueue(first).is_err());
    let blocked = sample(&q, initial.stamp, &mut rows);
    assert!(blocked.changed && rows.is_empty());
    assert!(q.owners()?.contains(&other));
    assert!(!q.owners()?.contains(&S));
    q.set_scope_accessible(S, true)?;
    assert_eq!(q.get(S, ids[0])?.phase, Phase::Paused);
    let restored = sample(&q, blocked.stamp, &mut rows);
    assert_eq!(rows[0].phase, Phase::Paused);
    let start = Instant::now();
    while q.get(other, ids[1])?.phase != Phase::Completed {
        assert!(start.elapsed() < std::time::Duration::from_secs(20));
        thread::sleep(std::time::Duration::from_millis(8));
    }
    if let Some(change) = q.refresh(S, restored.stamp, &mut rows) {
        assert!(!change.changed && change.completed.is_empty());
    }
    q.command(S, ids[0], Command::Resume)?;
    complete(&q, ids[0]);
    let done = sample(&q, restored.stamp, &mut rows);
    assert_eq!(done.completed[0].0, ids[0]);
    q.command(S, ids[0], Command::Forget)?;
    let forgotten = sample(&q, done.stamp, &mut rows);
    assert!(forgotten.changed && rows.is_empty());
    Ok(())
}

#[test]
fn segmented_resume_restart_relink_clear_preserves_files() -> Result<()> {
    // The UI snapshot intentionally skips a frame if queue cleanup still
    // holds the lock. Require a fresh stamp before the bounded deadline.
    fn snapshot(q: &Queue, previous: u64) -> (u64, Vec<zhi_data::downloads::Job>) {
        let start = Instant::now();
        loop {
            if let Some(rows) = q.snapshot(S, previous) {
                return rows;
            }
            assert!(
                start.elapsed() < std::time::Duration::from_secs(2),
                "queue did not publish a new stamp"
            );
            thread::sleep(std::time::Duration::from_millis(5));
        }
    }
    let profile = tempdir()?;
    let dir = tempdir()?;
    let server = Server::start(15);
    let existing = dir.path().join("样本 空间.bin");
    fs::write(&existing, b"unrelated")?;
    let q = Queue::open(profile.path())?;
    assert!(matches!(Queue::open(profile.path()), Err(Error::Busy)));
    let request = server.request(dir.path(), "resume");
    assert!(q.enqueue(request.clone()).is_err());
    assert_eq!(server.count(), 0);
    q.bind(S.environment, 2, Route::Direct)?;
    assert!(q.enqueue_approved(vec![request.clone()], Some(1)).is_err());
    assert_eq!(server.count(), 0);
    let (first, items) = snapshot(&q, 0);
    assert!(items.is_empty());
    let id = q.enqueue(request)?;
    until(&q, id, |j| j.received > 8000);
    q.command(S, id, Command::Pause)?;
    let stopped = q.get(S, id)?;
    assert_eq!(stopped.phase, Phase::Paused);
    assert!(stopped.resumable && stopped.received < LEN as u64);
    assert_eq!(stopped.parts.len(), 4);
    let (stamp, items) = snapshot(&q, first);
    assert_eq!(items[0].phase, Phase::Paused);
    assert!(stamp > first);
    assert!(q.list(T)?.is_empty());
    assert!(q.command(T, id, Command::Resume).is_err());
    drop(q);
    let q = Queue::open(profile.path())?;
    assert_eq!(q.get(S, id)?.received, stopped.received);
    assert!(q.command(S, id, Command::Resume).is_err());
    q.bind(S.environment, 3, Route::Direct)?;
    let before = server.count();
    assert!(
        q.batch_approved(S, &[id], Command::Resume, Some(2))
            .is_err()
    );
    assert_eq!(q.get(S, id)?.phase, Phase::Paused);
    assert_eq!(server.count(), before);
    q.command(S, id, Command::Resume)?;
    let done = complete(&q, id);
    assert_eq!(done.name, "样本 空间 (1).bin");
    assert_eq!(done.revision, 3);
    assert_eq!(fs::read(&existing)?, b"unrelated");
    let hits = server.data.hits.lock().unwrap().clone();
    assert!(
        hits[before..]
            .iter()
            .any(|h| h.range.is_some_and(|(start, _)| stopped
                .parts
                .iter()
                .any(|p| p.written > 0 && start as u64 == p.start + p.written))
                && h.if_range == "\"v1\"")
    );
    assert!(server.data.max.load(Ordering::SeqCst) >= 2);
    println!(
        "interrupted after {} bytes, {} ranges validated, {} simultaneous transfers observed, sha256={}",
        stopped.received,
        done.parts.len(),
        server.data.max.load(Ordering::SeqCst),
        done.sha256
    );
    let moved = dir.path().join("移动 后.bin");
    fs::rename(&done.path, &moved)?;
    assert!(q.relink(S, id, &existing).is_err());
    q.relink(S, id, &moved)?;
    assert_eq!(q.get(S, id)?.path, moved);
    q.verify_download(S, id)?;
    assert!(q.hold_download(S, id, &done.path).is_err());
    assert!(q.hold_download(T, id, &moved).is_err());
    let held = q.hold_download(S, id, &moved)?;
    assert_eq!(held.path(), moved.as_path());
    assert!(held.current(&q, T, id).is_err());
    assert!(held.current(&q, S, id + 1).is_err());
    assert_eq!(fs::read(held.path())?, bytes());
    #[cfg(windows)]
    {
        assert!(fs::rename(&moved, &done.path).is_err());
        assert!(fs::OpenOptions::new().write(true).open(&moved).is_err());
    }
    drop(held);
    assert!(q.recycle(T, id, &moved, false).is_err());
    assert!(q.recycle(S, id, &existing, false).is_err());
    fs::write(&moved, b"now different")?;
    assert!(q.recycle(S, id, &moved, false).is_err());
    assert_eq!(fs::read(&moved)?, b"now different");
    fs::write(&moved, bytes())?;
    {
        let hold = rusqlite::Connection::open(profile.path().join("transfers/queue.sqlite3"))?;
        hold.execute_batch("BEGIN IMMEDIATE")?;
        assert!(matches!(q.recycle(S, id, &moved, false), Err(Error::Busy)));
        assert_eq!(q.get(S, id)?.path, moved);
        assert_eq!(fs::read(&moved)?, bytes());
        let recovery = dir.path().join("智浏览器已移除");
        assert_eq!(fs::read_dir(recovery)?.count(), 0);
        hold.execute_batch("ROLLBACK")?;
    }
    let staged = q.recycle(S, id, &moved, false)?;
    assert!(q.hold_download(S, id, &staged).is_err());
    assert!(q.hold_location(T, id, &staged).is_err());
    assert!(q.hold_location(S, id, &moved).is_err());
    {
        let location = q.hold_location(S, id, &staged)?;
        assert_eq!(location.path(), staged.as_path());
        assert_eq!(fs::read(location.path())?, bytes());
        #[cfg(windows)]
        assert!(
            fs::File::options()
                .write(true)
                .open(location.path())
                .is_err()
        );
    }
    assert_eq!(q.get(S, id)?.recovery_from, Some(moved.clone()));
    assert!(!moved.exists());
    assert_eq!(fs::read(&staged)?, bytes());
    drop(q);
    let q = Queue::open(profile.path())?;
    assert_eq!(q.get(S, id)?.path, staged);
    fs::write(&moved, b"someone else")?;
    assert!(q.recycle(S, id, &staged, true).is_err());
    assert_eq!(fs::read(&moved)?, b"someone else");
    let unrelated = dir.path().join("另外的文件.bin");
    fs::rename(&moved, &unrelated)?;
    assert_eq!(q.recycle(S, id, &staged, true)?, moved);
    assert!(q.get(S, id)?.recovery_from.is_none());
    assert!(!staged.exists());
    println!("reversible move survives restart, stale path, hash mismatch and overwrite refused");
    let held = q.hold_download(S, id, &moved)?;
    q.command(S, id, Command::Forget)?;
    assert!(held.current(&q, S, id).is_err());
    drop(held);
    assert!(q.list(S)?.is_empty());
    assert_eq!(fs::read(&moved)?, bytes());
    assert_eq!(fs::read(&unrelated)?, b"someone else");
    Ok(())
}

#[test]
fn mutation_keeps_parts_changed_length_and_digest_never_publish() -> Result<()> {
    let profile = tempdir()?;
    let dir = tempdir()?;
    let server = Server::start(16);
    let q = Queue::open(profile.path())?;
    q.bind(S.environment, 1, Route::Direct)?;
    let id = q.enqueue(server.request(dir.path(), "original"))?;
    until(&q, id, |j| j.received > 8000);
    q.command(S, id, Command::Pause)?;
    let before = q.get(S, id)?;
    server.data.version.store(2, Ordering::SeqCst);
    q.command(S, id, Command::Resume)?;
    let changed = terminal(&q, id);
    assert_eq!(changed.phase, Phase::Changed);
    assert_eq!(changed.received, before.received);
    assert!(!changed.path.exists());
    assert!(
        fs::read_dir(profile.path().join("transfers/parts"))?
            .next()
            .is_some()
    );
    q.command(S, id, Command::Restart)?;
    complete(&q, id);
    server.data.delay.store(0, Ordering::SeqCst);
    let bad = q.enqueue(server.request(dir.path(), "bad-range"))?;
    assert_eq!(terminal(&q, bad).phase, Phase::Changed);
    assert!(!q.get(S, bad)?.path.exists());
    let mut req = server.request(dir.path(), "wrong-sha");
    req.expected_sha256 = "0".repeat(64);
    let mismatch = q.enqueue(req)?;
    let status = terminal(&q, mismatch);
    assert_eq!(status.phase, Phase::Changed);
    assert!(status.error.contains("SHA-256"));
    assert!(!status.path.exists());
    let mut req = server.request(dir.path(), "oversize");
    req.max_bytes = 123;
    let quota = q.enqueue(req)?;
    assert_eq!(terminal(&q, quota).phase, Phase::Failed);
    assert!(!q.get(S, quota)?.path.exists());
    Ok(())
}

#[test]
fn fail_closed_route_changes_cancellation_and_no_direct_fallback() -> Result<()> {
    let profile = tempdir()?;
    let dir = tempdir()?;
    let origin = Server::start(0);
    let proxy = Server::start(12);
    let q = Queue::open(profile.path())?;
    let mut req = origin.request(dir.path(), "strict-route");
    req.strict = true;
    q.bind(S.environment, 1, Route::Direct)?;
    assert!(q.enqueue(req.clone()).is_err());
    assert!(q.bind(S.environment, 0, Route::Direct).is_err());
    assert!(
        q.bind(
            S.environment,
            2,
            Route::Proxy("http://fake:secret@local.test".into())
        )
        .is_err()
    );
    q.bind(S.environment, 2, Route::Proxy(proxy.origin()))?;
    let id = q.enqueue(req)?;
    until(&q, id, |j| j.received > 4096);
    q.bind(S.environment, 3, Route::Blocked)?;
    assert_eq!(q.get(S, id)?.phase, Phase::Paused);
    assert!(q.command(S, id, Command::Resume).is_err());
    assert!(q.bind(S.environment, 2, Route::Direct).is_err());
    let port = TcpListener::bind("127.0.0.1:0")?;
    let dead = format!("http://{}", port.local_addr()?);
    drop(port);
    q.bind(S.environment, 3, Route::Proxy(dead))?;
    q.command(S, id, Command::Resume)?;
    let failed = terminal(&q, id);
    assert_eq!(failed.phase, Phase::Failed);
    assert_eq!(origin.count(), 0);
    q.bind(S.environment, 4, Route::Proxy(proxy.origin()))?;
    q.command(S, id, Command::Retry)?;
    complete(&q, id);
    assert_eq!(origin.count(), 0);
    assert!(
        proxy
            .data
            .hits
            .lock()
            .unwrap()
            .iter()
            .all(|h| h.path.starts_with(&origin.origin()))
    );
    let stalled = q.enqueue(origin.request(dir.path(), "stall"))?;
    until(&q, stalled, |j| j.phase == Phase::Running);
    let since = Instant::now();
    q.command(S, stalled, Command::Cancel)?;
    assert_eq!(q.get(S, stalled)?.phase, Phase::Cancelled);
    println!(
        "{} requests through explicit proxy, direct origin hits={}, cancellation={}ms",
        proxy.count(),
        origin.count(),
        since.elapsed().as_millis()
    );
    Ok(())
}

#[test]
fn tray_pause_stops_running_and_queued_work_without_resuming_any_owner() -> Result<()> {
    fn pending(q: &Queue) -> usize {
        let start = Instant::now();
        loop {
            if let Some(count) = q.pending_count() {
                return count;
            }
            assert!(start.elapsed() < std::time::Duration::from_secs(2));
            thread::sleep(std::time::Duration::from_millis(3));
        }
    }
    let profile = tempdir()?;
    let dir = tempdir()?;
    let server = Server::start(10);
    let q = Queue::open(profile.path())?;
    q.bind(S.environment, 1, Route::Direct)?;
    q.bind(T.environment, 3, Route::Direct)?;
    q.limits(1, 180_000)?;
    let mut second = server.request(dir.path(), "waiting");
    second.scope = T;
    let ids = q.enqueue_all(vec![server.request(dir.path(), "active"), second])?;
    until(&q, ids[0], |j| j.phase == Phase::Running && j.received > 0);
    assert_eq!(q.get(T, ids[1])?.phase, Phase::Queued);
    assert_eq!(pending(&q), 2);
    assert_eq!(q.pause_all()?, 2);
    assert_eq!(q.pause_all()?, 0);
    assert_eq!(pending(&q), 0);
    let stopped = q.get(S, ids[0])?;
    assert!(stopped.received > 0 && stopped.phase == Phase::Paused);
    assert_eq!(q.get(T, ids[1])?.phase, Phase::Paused);
    drop(q);
    let q = Queue::open(profile.path())?;
    assert_eq!(pending(&q), 0);
    q.bind(S.environment, 2, Route::Direct)?;
    q.command(S, ids[0], Command::Resume)?;
    let done = complete(&q, ids[0]);
    assert_eq!(fs::read(done.path)?, bytes());
    assert_eq!(q.get(T, ids[1])?.phase, Phase::Paused);
    assert_eq!(pending(&q), 0);
    Ok(())
}

#[test]
fn session_lock_retains_only_verified_active_jobs_and_cannot_admit_new_traffic() -> Result<()> {
    let profile = tempdir()?;
    let dir = tempdir()?;
    let server = Server::start(7);
    let q = Queue::open(profile.path())?;
    q.bind(S.environment, 1, Route::Direct)?;
    q.bind(T.environment, 3, Route::Direct)?;
    q.limits(2, 180_000)?;
    let mut other = server.request(dir.path(), "disallowed");
    other.scope = T;
    let ids = q.enqueue_all(vec![
        server.request(dir.path(), "allowed"),
        other,
        server.request(dir.path(), "pending"),
    ])?;
    until(&q, ids[0], |j| j.received > 0);
    assert_eq!(q.get(T, ids[1])?.phase, Phase::Running);
    assert_eq!(q.get(S, ids[2])?.phase, Phase::Queued);
    let retained = q.session_lock(|job, route| {
        job.scope == S && job.revision == 1 && *route == Route::Direct
    })?;
    assert_eq!(retained, std::collections::HashSet::from([S.environment]));
    assert_eq!(q.get(T, ids[1])?.phase, Phase::Paused);
    assert_eq!(q.get(S, ids[2])?.phase, Phase::Paused);
    assert!(matches!(
        q.enqueue(server.request(dir.path(), "blocked")),
        Err(Error::Denied)
    ));
    assert!(matches!(
        q.command(S, ids[2], Command::Resume),
        Err(Error::Denied)
    ));
    complete(&q, ids[0]);
    assert_eq!(q.get(S, ids[2])?.received, 0);
    q.session_unlock()?;
    assert!(matches!(
        q.command(S, ids[2], Command::Resume),
        Err(Error::Denied)
    ));
    q.bind(S.environment, 2, Route::Direct)?;
    assert_eq!(q.get(S, ids[2])?.phase, Phase::Paused);
    q.command(S, ids[2], Command::Resume)?;
    until(&q, ids[2], |j| j.received > 0);
    assert!(!q.session_lock(|_, _| true)?.is_empty());
    // Sleep follows an earlier lock and overrides the original permission.
    assert!(q.session_lock(|_, _| false)?.is_empty());
    assert_eq!(q.get(S, ids[2])?.phase, Phase::Paused);
    q.session_unlock()?;
    q.bind(S.environment, 3, Route::Direct)?;
    q.command(S, ids[2], Command::Resume)?;
    complete(&q, ids[2]);
    assert_eq!(q.get(T, ids[1])?.phase, Phase::Paused);
    Ok(())
}

#[test]
fn queued_pause_priority_aggregate_rate_and_collision_at_publish() -> Result<()> {
    let profile = tempdir()?;
    let dir = tempdir()?;
    let server = Server::start(2);
    let q = Queue::open(profile.path())?;
    q.bind(S.environment, 1, Route::Direct)?;
    q.limits(1, 400_000)?;
    let ids = q.enqueue_all(
        ["current", "low", "high"]
            .map(|key| server.request(dir.path(), key))
            .to_vec(),
    )?;
    until(&q, ids[0], |j| j.phase == Phase::Running);
    assert!(q.batch(S, &[ids[1], 999], Command::Pause).is_err());
    assert_eq!(q.get(S, ids[1])?.phase, Phase::Queued);
    q.batch(S, &ids[1..], Command::Pause)?;
    assert_eq!(q.get(S, ids[1])?.phase, Phase::Paused);
    let path = q.get(S, ids[0])?.path;
    fs::write(&path, b"another program")?;
    let first = complete(&q, ids[0]);
    assert_ne!(first.path, path);
    assert_eq!(fs::read(&path)?, b"another program");
    q.command(S, ids[2], Command::Priority(8))?;
    q.batch(S, &ids[1..], Command::Resume)?;
    until(&q, ids[2], |j| j.phase == Phase::Running);
    assert_eq!(q.get(S, ids[1])?.phase, Phase::Queued);
    let started = Instant::now();
    q.limits(2, 300_000)?;
    let a = complete(&q, ids[1]);
    let b = complete(&q, ids[2]);
    assert_ne!(a.path, b.path);
    let elapsed = started.elapsed().as_secs_f64();
    println!(
        "two tasks, {} bytes, aggregate 300000 B/s limit, elapsed {elapsed:.3}s, effective {:.1} B/s",
        LEN * 2,
        LEN as f64 * 2.0 / elapsed
    );
    assert!(elapsed > 1.45);
    Ok(())
}

#[test]
fn retry_limits_fallback_and_unsafe_inputs() -> Result<()> {
    let profile = tempdir()?;
    let dir = tempdir()?;
    let server = Server::start(1);
    let q = Queue::open(profile.path())?;
    q.bind(S.environment, 1, Route::Direct)?;
    let template = server.request(dir.path(), "unsafe");
    for name in [
        "NUL.txt",
        "COM1",
        "COM0 .bin",
        "lpt0.zip",
        "lpt²",
        "CONIN$",
        "../bad.bin",
        "a:b",
        "尾随.",
        " x",
        "a\u{202e}txt.exe",
    ] {
        let mut req = template.clone();
        req.name = name.into();
        assert!(q.enqueue(req).is_err());
    }
    for url in [
        "https://a.test/?auth=fake",
        "https://x.test/path#private",
        "file:///abc",
        "https://user:fake@x.test/",
    ] {
        let mut req = template.clone();
        req.url = url.into();
        assert!(q.enqueue(req).is_err());
    }
    let mut private = template.clone();
    private.private = true;
    assert!(q.enqueue(private).is_err());
    assert_eq!(server.count(), 0);
    for key in ["flaky", "cut", "whole", "weak", "denied", "redirect"] {
        let mut req = server.request(dir.path(), key);
        req.retries = 2;
        let id = q.enqueue(req)?;
        let result = terminal(&q, id);
        if matches!(key, "cut" | "flaky") {
            assert_eq!(result.attempts, 2)
        }
        if matches!(key, "denied" | "redirect") {
            assert_eq!(result.phase, Phase::Failed);
            assert_eq!(result.attempts, 1);
        } else {
            let j = complete(&q, id);
            if matches!(key, "whole" | "weak") {
                assert!(!j.resumable);
                assert_eq!(j.parts.len(), 1)
            } else {
                assert!(j.resumable)
            }
        }
    }
    let hits = server.data.hits.lock().unwrap();
    assert_eq!(hits.iter().filter(|h| h.path == "/whole").count(), 1);
    assert_eq!(hits.iter().filter(|h| h.path == "/weak").count(), 2);
    drop(hits);
    Ok(())
}

#[test]
fn scoped_defaults_directories_and_legacy_choices_are_explicit_and_stale_safe() -> Result<()> {
    use zhi_data::{
        LegacyLayout,
        downloads::{Defaults, Organize},
    };
    let profile = tempdir()?;
    let root = tempdir()?;
    let new_root = tempdir()?;
    let q = Queue::open(profile.path())?;
    let defaults = q.defaults(S)?;
    assert_eq!(defaults, Defaults::default());
    let old = LegacyLayout {
        settings: serde_json::json!({"personal":{"bandwidth":4096,"retries":3,"organize":"type","rememberPaths":true},
            "downloader":{"defaultThreads":2,"maxConcurrent":6,"externalDownloaderPath":"DO_NOT_COPY"}}),
        ..Default::default()
    };
    let (next, notes) = defaults.preview_legacy(&old);
    assert!(!notes.join("").contains("DO_NOT_COPY"));
    assert_eq!(
        next,
        Defaults {
            threads: 2,
            retries: 3,
            limit_kib: 4096,
            organize: Organize::Type
        }
    );
    assert_eq!(q.defaults(S)?, defaults);
    q.set_defaults(S, defaults, next)?;
    assert_eq!(q.defaults(T)?, defaults);
    assert!(matches!(
        q.set_defaults(S, defaults, next),
        Err(Error::Conflict)
    ));
    assert!(
        q.set_defaults(S, next, Defaults { threads: 0, ..next })
            .is_err()
    );
    assert!(
        q.set_defaults(
            S,
            next,
            Defaults {
                limit_kib: u64::MAX,
                ..next
            }
        )
        .is_err()
    );
    assert_eq!(q.defaults(S)?, next);
    q.remember(S, Rule::Environment, Some(root.path()))?;
    q.remember(S, Rule::Extension("pdf".into()), Some(root.path()))?;
    let before = q.remembered(S)?;
    assert_eq!(before.len(), 2);
    assert!(q.remembered(T)?.is_empty());
    q.remember(S, Rule::Environment, Some(new_root.path()))?;
    assert!(matches!(
        q.remove_remembered(S, &before),
        Err(Error::Conflict)
    ));
    let entries = q.remembered(S)?;
    assert_eq!(entries.len(), 2);
    assert!(q.remove_remembered(T, &entries).is_err());
    q.set_scope_accessible(S, false)?;
    assert!(q.defaults(S).is_err());
    assert!(q.remembered(S).is_err());
    assert!(q.remove_remembered(S, &entries).is_err());
    q.set_scope_accessible(S, true)?;
    drop(q);
    let q = Queue::open(profile.path())?;
    assert_eq!(q.defaults(S)?, next);
    q.remove_remembered(S, &entries)?;
    assert!(q.remembered(S)?.is_empty());
    assert!(root.path().is_dir() && new_root.path().is_dir());
    q.set_defaults(S, next, defaults)?;
    assert_eq!(q.defaults(S)?, defaults);
    Ok(())
}

#[test]
fn type_and_site_preview_are_pure_and_collisions_leave_prior_contents_intact() -> Result<()> {
    use zhi_data::downloads::Organize;
    let profile = tempdir()?;
    let root = tempdir()?;
    let server = Server::start(0);
    let q = Queue::open(profile.path())?;
    q.bind(S.environment, 3, Route::Direct)?;
    let mut req = server.request(root.path(), "grouped");
    req.name = "报告.pdf".into();
    req.organize = Organize::Type;
    let docs = root.path().join("文档");
    assert_eq!(req.organized_directory()?, docs);
    assert!(!docs.exists());
    assert_eq!(server.count(), 0);
    assert!(q.enqueue_approved(vec![req.clone()], Some(2)).is_err());
    assert!(!docs.exists());
    fs::create_dir(&docs)?;
    let prior = docs.join("报告.pdf");
    fs::write(&prior, b"previous")?;
    let done = complete(&q, q.enqueue(req)?);
    assert_eq!(done.path, docs.join("报告 (1).pdf"));
    assert_eq!(fs::read(&prior)?, b"previous");
    let mut site = server.request(root.path(), "by-host");
    site.organize = Organize::Site;
    let expected = root.path().join("127.0.0.1");
    assert_eq!(site.organized_directory()?, expected);
    assert!(!expected.exists());
    let second = complete(&q, q.enqueue(site)?);
    assert_eq!(second.path.parent(), Some(expected.as_path()));
    let mut bad = server.request(root.path(), "denied");
    bad.url = "https://con.invalid/".into();
    bad.organize = Organize::Site;
    assert!(bad.organized_directory().is_err());
    drop(q);
    let q = Queue::open(profile.path())?;
    assert_eq!(q.get(S, done.id)?.path, done.path);
    q.verify_download(S, second.id)?;
    Ok(())
}

#[test]
fn document_protection_revokes_items_and_drafts_in_only_one_scope() -> Result<()> {
    let mut r = Resources::default();
    let sample = serde_json::json!({"method":"GET","url":"https://fixture.test/track.mp4","status":206,"mime":"video/mp4","size":2078});
    let stamp = r.access(S, 1, 11).unwrap();
    for (scope, tab, doc) in [(S, 1, 11), (S, 1, 12), (S, 2, 11), (T, 1, 11)] {
        assert!(r.observe(scope, tab, doc, &sample, false)?);
    }
    let prior = r.list(S, 1, 11)[0].id;
    assert_eq!(r.protect(S, 1, 11, true), 1);
    assert_eq!(r.protect(S, 1, 11, true), 0);
    assert_eq!(r.access(S, 1, 11), None);
    assert!(!r.observe(S, 1, 11, &sample, false)?);
    assert!(r.list(S, 1, 11).is_empty());
    for (scope, tab, doc) in [(S, 1, 12), (S, 2, 11), (T, 1, 11)] {
        assert_eq!(r.list(scope, tab, doc).len(), 1);
        assert_eq!(r.access(scope, tab, doc), Some(0));
    }
    r.retain_documents(|s, t, d| (s, t, d) == (S, 1, 11));
    assert!(r.is_empty() && r.tracking());
    assert!(!r.observe(S, 1, 11, &sample, false)?);
    r.protect(S, 1, 11, false);
    let current = r.access(S, 1, 11).unwrap();
    assert_ne!(current, stamp);
    assert!(r.list(S, 1, 11).is_empty());
    assert!(r.observe(S, 1, 11, &sample, false)?);
    assert_ne!(r.list(S, 1, 11)[0].id, prior);
    r.protect(S, 1, 11, true);
    r.protect(S, 1, 11, false);
    assert_ne!(r.access(S, 1, 11), Some(current));
    assert!(r.is_empty());
    r.retain_documents(|_, _, _| false);
    assert!(!r.tracking());
    Ok(())
}

#[test]
fn targeted_resources_and_download_folder_precedence() -> Result<()> {
    let mut r = Resources::default();
    let data = serde_json::json!({"method":"GET","url":"https://fixture.test/Beta.PDF","status":200,"mime":"application/pdf","size":2078});
    assert!(!r.observe(S, 1, 1, &data, true)?);
    assert!(r.observe(S, 1, 1, &data, false)?);
    assert!(!r.observe(S, 1, 1, &data, false)?);
    assert!(r.observe(S, 1, 2, &data, false)?);
    assert!(r.observe(T, 1, 1, &data, false)?);
    let mut private = data.clone();
    private["sensitive"] = true.into();
    assert!(!r.observe(T, 1, 2, &private, false)?);
    let result = r.find(
        S,
        1,
        1,
        Filter {
            query: "beta",
            category: Some(Category::Document),
            min_size: 2000,
            max_size: Some(3000),
            format: "pdf",
        },
    );
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].seen, 2);
    assert_eq!(r.clear(S, 1, 1), 1);
    assert_eq!(r.list(S, 1, 2).len(), 1);
    assert_eq!(r.clear_environment(S.environment), 1);
    assert_eq!(r.list(T, 1, 1).len(), 1);
    let profile = tempdir()?;
    let fallback = tempdir()?;
    let docs = tempdir()?;
    let site = tempdir()?;
    let q = Queue::open(profile.path())?;
    q.remember(S, Rule::Environment, Some(fallback.path()))?;
    q.remember(S, Rule::Extension(".PDF".into()), Some(docs.path()))?;
    q.remember(S, Rule::Site("fixture.test".into()), Some(site.path()))?;
    drop(q);
    let q = Queue::open(profile.path())?;
    assert_eq!(
        q.destination(S, "https://fixture.test/", "file.pdf")?
            .unwrap()
            .directory,
        site.path()
    );
    assert_eq!(
        q.destination(S, "https://other.test/", "file.pdf")?
            .unwrap()
            .directory,
        docs.path()
    );
    assert_eq!(
        q.destination(S, "https://other.test/", "file.wav")?
            .unwrap()
            .directory,
        fallback.path()
    );
    assert!(
        q.destination(T, "https://fixture.test/", "file.pdf")?
            .is_none()
    );
    thread::yield_now();
    Ok(())
}
