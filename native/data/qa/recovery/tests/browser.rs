//! Explicitly invoked only on clean QA packages staged by the integrator.
//! Every process uses an isolated profile root. No installations or online updates.
#[path = "../../../tests/support/png.rs"]
mod synthetic;
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Child, Command},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use zhi_data::{Kind, Record, Scope, Store};
use zhi_recovery_qa::{
    Decision, Error, Launch, Manager, Manifest, Offer, Release, Result, keypair,
};

const S: Scope = Scope {
    workspace: 1,
    environment: 1,
};

struct Origin {
    alive: Arc<AtomicBool>,
    requests: Arc<AtomicUsize>,
    url: String,
    thread: Option<thread::JoinHandle<()>>,
}
impl Origin {
    fn start() -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let url = format!("http://{}/r9-health", listener.local_addr()?);
        listener.set_nonblocking(true)?;
        let alive = Arc::new(AtomicBool::new(true));
        let flag = alive.clone();
        let requests = Arc::new(AtomicUsize::new(0));
        let count = requests.clone();
        let worker = thread::spawn(move || {
            while flag.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut socket, _)) => {
                        let _ = socket.set_nonblocking(false);
                        let _ = socket.set_read_timeout(Some(Duration::from_millis(800)));
                        let mut msg = [0; 8192];
                        if let Ok(n) = socket.read(&mut msg)
                            && msg[..n].starts_with(b"GET /r9-health ")
                        {
                            count.fetch_add(1, Ordering::SeqCst);
                        }
                        let page = "<title>R9 Local QA</title><link rel=icon href=data:,><main>R9 local app smoke</main>";
                        let _ = write!(
                            socket,
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html;charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n{page}",
                            page.len()
                        );
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(15))
                    }
                    _ => break,
                }
            }
        });
        Ok(Self {
            alive,
            requests,
            url,
            thread: Some(worker),
        })
    }
}
impl Drop for Origin {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn receipt(app: &Launch) -> Option<Value> {
    let bytes = fs::read(app.profile.join("qa-window-1.json")).ok()?;
    serde_json::from_slice(&bytes).ok()
}
fn close(child: &mut Child, path: &Path, denied: bool) -> Result<(bool, bool)> {
    if let Some(code) = child.try_wait()? {
        return Ok((code.success(), false));
    }
    // A refused profile must finish on its own. Do not race its short-lived
    // process with a request to close a window that never opened.
    let sent = if denied {
        false
    } else {
        let mut helper = Command::new("powershell.exe");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            helper.creation_flags(0x0800_0000);
        }
        let status=helper.args(["-NoProfile","-NonInteractive","-Command",
            "$ErrorActionPreference='Stop'; try { $p = [System.Diagnostics.Process]::GetProcessById([int]$env:ZHI_R9_PROCESS_ID); if ([IO.Path]::GetFullPath($p.MainModule.FileName) -ne [IO.Path]::GetFullPath($env:ZHI_R9_EXE)) {exit 43}; if (!$p.CloseMainWindow()) {exit 44} } catch {exit 45}"])
            .env("ZHI_R9_PROCESS_ID",child.id().to_string())
            .env("ZHI_R9_EXE",path)
            .status()?;
        if !status.success() {
            eprintln!("failed to close owned QA window, helper status {status}");
        }
        status.success()
    };
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(15) {
        if let Some(code) = child.try_wait()? {
            return Ok((sent && code.success(), false));
        }
        thread::sleep(Duration::from_millis(100));
    }
    // Only this disposable child, created in a random QA slot, can be killed.
    child.kill()?;
    child.wait()?;
    Ok((false, true))
}

fn launch(app: &Launch, artifacts: &Path, label: &str, expected_failure: bool) -> Result<()> {
    let origin = Origin::start()?;
    let parent = app.profile.parent().ok_or(Error::UnsafePath)?;
    let previous = app.profile.join("qa-window-1.json");
    if app.profile.join("startup-error.txt").try_exists()? {
        return Err(Error::Changed);
    }
    if previous.exists() {
        fs::remove_file(previous)?
    }
    let mut child = Command::new(&app.exe)
        .current_dir(&app.app)
        .arg(format!("--profile-root={}", parent.display()))
        .arg(&origin.url)
        .spawn()?;
    let start = Instant::now();
    let mut marker = None;
    let mut early = None;
    while start.elapsed() < Duration::from_secs(35) {
        if app.profile.join("startup-error.txt").exists() {
            break;
        }
        if let Some(code) = child.try_wait()? {
            early = Some(code);
            break;
        }
        if let Some(v) = receipt(app) {
            // Build A predates grant-count tracing. Absence is recorded as
            // unknown; a reported non-zero count always fails the smoke.
            let grants_clean = v
                .get("grants")
                .map_or(app.release.sequence == 1, |n| n == 0);
            let loaded = v["window"] == 1
                && grants_clean
                && v["loading"] == false
                && v["web"].as_array().is_some_and(|views| !views.is_empty())
                && v["error"] == ""
                && origin.requests.load(Ordering::SeqCst) > 0;
            marker = Some(
                json!({"window":v["window"],"ws":v["ws"],"env":v["env"],"size":v["size"],
                "web":v["web"],"loading":v["loading"],"life":v["life"],"grants":v["grants"],"grants_reported":v.get("grants").is_some(),
                "no_navigation_error":v["error"]=="","style":v["style"],"tabs":v["tabs"]}),
            );
            if loaded {
                break;
            }
        }
        thread::sleep(Duration::from_millis(120))
    }
    let first_ms = start.elapsed().as_millis();
    let (normal, forced) = close(&mut child, &app.exe, expected_failure)?;
    let has_error = app.profile.join("startup-error.txt").exists();
    let requests = origin.requests.load(Ordering::SeqCst);
    let report = json!({"build":app.release.version,"pid":child.id(),"initialization_ms":first_ms,"window":marker,
        "origin_requests":requests,"startup_error":has_error,"normal_exit":normal,"early_exit":early.is_some(),
        "forced_exit":forced, "exit_code":child.wait()?.code()});
    fs::write(
        artifacts.join(format!("{label}.json")),
        serde_json::to_vec_pretty(&report)?,
    )?;
    println!("{label} {report}");
    if expected_failure {
        assert!(
            has_error && requests == 0 && !forced,
            "startup denial must not navigate and must exit on its own"
        );
        return Err(Error::Boot);
    }
    if early.is_some()
        || !normal
        || has_error
        || requests == 0
        || marker.as_ref().is_none_or(|m| {
            m["loading"] != false
                || (m["grants_reported"] == true && m["grants"] != 0)
                || (app.release.sequence > 1 && m["grants_reported"] != true)
                || m["no_navigation_error"] != true
                || m["web"].as_array().is_none_or(Vec::is_empty)
        })
    {
        return Err(Error::Boot);
    }
    let db = Store::read_only(&app.profile)?;
    if db.search(S, Some(Kind::Note), "独立资料", 1)?.len() != 1 {
        return Err(Error::Changed);
    }
    Ok(())
}

fn roots() -> (PathBuf, PathBuf) {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(4)
        .unwrap();
    let base = repo.join("tmp/v5");
    let evidence = tempfile::Builder::new()
        .prefix("r9-evidence-")
        .tempdir_in(base.join("data"))
        .unwrap()
        .keep();
    println!(
        "evidence {}",
        evidence.file_name().unwrap().to_string_lossy()
    );
    (base, evidence)
}

fn fixed_alpha(manifest: &Manifest, version: &str) -> Result<()> {
    // This exercise is tied to historical QA binaries. A fresh ephemeral test
    // key cannot establish whether the folder still holds that exact release.
    let expected: Value = serde_json::from_str(include_str!("alpha-manifests.json"))?;
    let common = expected["shared"].as_object().ok_or(Error::Integrity)?;
    let specific = expected[version].as_object().ok_or(Error::Target)?;
    if manifest.release.version != version
        || common.len() + specific.len() != manifest.files.len()
        || !manifest.files.iter().all(|item| {
            common
                .get(&item.name)
                .or_else(|| specific.get(&item.name))
                .and_then(Value::as_str)
                == Some(item.sha256.as_str())
        })
    {
        return Err(Error::Integrity);
    }
    Ok(())
}

fn reject_newer_profile(app: &Launch, root: &Path, evidence: &Path) -> Result<()> {
    // Only the pinned QA alpha.2 binary has this expected schema ceiling.
    // Never pass the active profile itself to a deliberately incompatible build.
    if app.release.version != "5.0.0-alpha.2" {
        return Err(Error::Target);
    }
    let active = Store::read_only(&app.profile)?.verification()?;
    for schema in [3, 4, 5] {
        let label = format!("alpha2-deny-schema-{schema}");
        let profile = root.join(&label).join("Default");
        fs::create_dir_all(&profile)?;
        Store::read_only(&app.profile)?.backup(profile.join("library.sqlite3"))?;
        let mut db = Store::open(&profile)?;
        if schema == 5 {
            db.set_share_allowed(S, false)?;
        }
        let image = if schema == 3 {
            db.set_history_rule(
                S,
                "",
                Default::default(),
                zhi_data::HistoryRule {
                    days: 1,
                    bytes: 1024,
                },
            )?;
            None
        } else {
            Some(db.save_screenshot(
                &Record {
                    scope: S,
                    title: "合成附件".into(),
                    ..Default::default()
                },
                &synthetic::sample(),
            )?)
        };
        let before = db.verification()?;
        drop(db);
        let isolated = Launch {
            profile,
            ..app.clone()
        };
        assert!(matches!(
            launch(&isolated, evidence, &label, true),
            Err(Error::Boot)
        ));
        let after = Store::read_only(&isolated.profile)?;
        if schema == 5 {
            assert!(!after.share_allowed(S)?);
        }
        assert_eq!(before.sha256, after.verification()?.sha256);
        if let Some(record) = image {
            assert_eq!(
                after.screenshot(S, record.id, record.version)?,
                Some(synthetic::sample())
            );
        } else {
            assert_eq!(after.history_review(S, "", 0)?.rule.days, 1);
        }
        assert_eq!(
            Store::read_only(&app.profile)?.verification()?.sha256,
            active.sha256
        );
        println!("schema {schema} refused before navigation, both independent profiles retained");
    }
    Ok(())
}

#[test]
#[ignore = "requires isolated stock QA browser package, desktop and local HTTP"]
fn native_browser() {
    run().unwrap()
}
fn run() -> Result<()> {
    let (base, evidence) = roots();
    let rehearsal = tempfile::Builder::new()
        .prefix("r9-browser-")
        .tempdir_in(base.join("data"))?;
    let signer = keypair()?;
    let pinned = signer.verifying_key();
    fs::write(evidence.join("package-public.key"), pinned.as_bytes())?;
    let manager = Manager::create(&rehearsal.path().join("lab"), pinned)?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    Store::open(manager.seed())?.save(&Record {
        scope: S,
        title: "独立资料".into(),
        body: "仅供合成本地试启动".into(),
        ..Default::default()
    })?;
    let a = base.join("version-a");
    fs::create_dir_all(manager.seed().join("attachments"))?;
    let fixture = "名称,数量\n雪山资料,2\n";
    fs::write(manager.seed().join("attachments/统计.csv"), fixture)?;
    let release = Release {
        version: "5.0.0-alpha.1".into(),
        sequence: 1,
        program: "zhi5.exe".into(),
        engine: "libcef.dll".into(),
    };
    let first = Offer::prepare(&signer, &a, release, now, 86400)?;
    fs::write(evidence.join("offer-a.json"), serde_json::to_vec(&first)?)?;
    let manifest = first.verify(&pinned, now, 0, &a)?;
    fixed_alpha(&manifest, "5.0.0-alpha.1")?;
    println!(
        "A signed {} files, {} bytes",
        manifest.files.len(),
        manifest.files.iter().map(|f| f.size).sum::<u64>()
    );
    let staged = manager.prepare(&a, &first, now, None)?;
    let active = manager.trial(now, |app| launch(app, &evidence, "boot-a", false))?;
    assert_eq!(active, staged);
    assert_eq!(manager.recover(now)?, Decision::Trusted(active.clone()));
    {
        let version =
            std::env::var("ZHI_QA_R9_VERSION_B").unwrap_or_else(|_| "5.0.0-alpha.2".into());
        let b = base.join("version-b");
        let release = Release {
            version,
            sequence: 2,
            program: "zhi5.exe".into(),
            engine: "libcef.dll".into(),
        };
        let next = Offer::prepare(&signer, &b, release, now, 86400)?;
        let second_manifest = next.verify(&pinned, now, 1, &b)?;
        fixed_alpha(&second_manifest, "5.0.0-alpha.2")?;
        assert!(second_manifest.files != manifest.files);
        println!(
            "B signed {} files, {} bytes",
            second_manifest.files.len(),
            second_manifest.files.iter().map(|f| f.size).sum::<u64>()
        );
        fs::write(evidence.join("offer-b.json"), serde_json::to_vec(&next)?)?;
        let staged = manager.prepare(&b, &next, now, None)?;
        assert!(manager.has_pending()?);
        assert_eq!(
            fs::read_to_string(staged.profile.join("attachments/统计.csv"))?,
            fixture
        );
        assert_eq!(manager.recover(now)?, Decision::Trusted(active.clone()));
        assert!(!manager.has_pending()?);
        assert_eq!(manager.high_watermark()?, 1);
        println!(
            "interrupted between preparing B and switching. Restored A and retained B snapshot"
        );
        manager.prepare(&b, &next, now, None)?;
        let bad = manager.trial(now, |app| {
            // Valid SQLite, invalid browser schema. This must fail before navigation.
            Store::open(&app.profile)?.save_state(r#"{"version":99999}"#)?;
            launch(app, &evidence, "bad-b", true)
        });
        assert!(matches!(bad, Err(Error::Boot)));
        assert_eq!(manager.recover(now)?, Decision::Trusted(active.clone()));
        assert_eq!(manager.high_watermark()?, 1);
        assert_eq!(manager.failed_profiles()?.len(), 2);
        manager.prepare(&b, &next, now, None)?;
        let second = manager.trial(now, |app| launch(app, &evidence, "boot-b", false))?;
        assert_eq!(manager.high_watermark()?, 2);
        reject_newer_profile(&second, rehearsal.path(), &evidence)?;
        assert_eq!(
            fs::read_to_string(second.profile.join("attachments/统计.csv"))?,
            fixture
        );
        Store::open(&second.profile)?.save(&Record {
            scope: S,
            title: "新增资料 B".into(),
            ..Default::default()
        })?;
        // Only the private *copy* is tampered, never the input package.
        fs::write(second.app.join("resources.pak"), b"corrupt")?;
        assert_eq!(manager.recover(now)?, Decision::RolledBack(active.clone()));
        assert_eq!(manager.high_watermark()?, 2);
        assert_eq!(manager.failed_profiles()?.len(), 3);
        assert_eq!(manager.recover(now)?, Decision::Trusted(active.clone()));
        launch(&active, &evidence, "rollback-a", false)?;
        let offline = evidence.join("offline-export.json");
        let n = Store::read_only(&second.profile)?.export(S, &offline)?;
        assert!(fs::read_to_string(&offline)?.contains("新增资料 B"));
        assert!(
            Store::read_only(&active.profile)?
                .search(S, None, "新增资料 B", 1)?
                .is_empty()
        );
        println!(
            "verified corrupted B runtime rollback to A, no implicit retry, preserved {n} records in B offline export"
        );
        next.verify(&pinned, now, 1, &b)?;
    }
    first.verify(&pinned, now, 0, &a)?;
    println!("all input package SHA-256 digests unchanged");
    Ok(())
}
