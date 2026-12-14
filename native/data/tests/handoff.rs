use std::{fs, path::Path, process::Command};
use zhi_data::{
    Error, Result, Scope,
    downloads::{Downloader, Queue, Request, Route},
};

#[test]
fn external_path_spaces_discovery_approval_revalidation_and_rejection() -> Result<()> {
    use sha2::{Digest, Sha256};
    let profile = tempfile::tempdir()?;
    let dir = tempfile::Builder::new()
        .prefix("zhi-qa-handoff-路径 空格-")
        .tempdir()?;
    let exe = dir.path().join("test receiver.exe");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/receiver.rs");
    let status = Command::new("rustc")
        .arg(source)
        .arg("--edition=2024")
        .arg("-o")
        .arg(&exe)
        .status()?;
    assert!(status.success());
    let s = Scope {
        workspace: 1,
        environment: 3,
    };
    let q = Queue::open(profile.path())?;
    q.bind(s.environment, 1, Route::Direct)?;
    let receipts = || {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            if let Some(items) = q.dispatches(s) {
                break items;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
    };
    let mut last_ticket = 0;
    let claims = || {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            if let Some(view) = q.public_download_blocks(0) {
                break view.by_scope;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
    };
    let req = Request {
        scope: s,
        tab: 1,
        document: 2,
        name: "合成 & 中文 样本.txt".into(),
        url: "http://127.0.0.1:9/synthetic?mode=qa&item=2".into(),
        public: true,
        ..Default::default()
    };
    let missing = q.external_preview(Downloader::Idm, dir.path().join("IDMan.exe"), req.clone());
    assert!(missing.is_err());
    let mut strict = req.clone();
    strict.strict = true;
    assert!(matches!(
        q.external_preview(Downloader::Custom, &exe, strict),
        Err(Error::Denied)
    ));
    let cancel = q.external_preview(Downloader::Custom, &exe, req.clone())?;
    assert!(q.handoff(cancel, false).is_err());
    assert!(!exe.with_extension("args").exists());
    let pending = q.external_preview(Downloader::Custom, &exe, req.clone())?;
    q.replace_native(s, &[Sha256::digest(req.url.as_bytes()).into()])?;
    assert!(matches!(q.handoff(pending, true), Err(Error::Conflict)));
    assert!(claims().is_empty());
    assert!(!exe.with_extension("args").exists());
    q.replace_native(s, &[])?;
    let stale = q.external_preview(Downloader::Custom, &exe, req.clone())?;
    q.bind(s.environment, 2, Route::Blocked)?;
    assert!(q.handoff(stale, true).is_err());
    q.bind(s.environment, 3, Route::Direct)?;
    let tampered = dir.path().join("changed.exe");
    fs::copy(&exe, &tampered)?;
    let replaced = q.external_preview(Downloader::Custom, &tampered, req.clone())?;
    fs::write(&tampered, b"MZbad")?;
    assert!(matches!(q.handoff(replaced, true), Err(Error::Changed)));
    for (kind, name) in [
        (Downloader::Idm, "IDMan.exe"),
        (Downloader::Fdm, "fdm.exe"),
        (Downloader::Ndm, "NeatDM.exe"),
        (Downloader::Custom, "Custom Tool.exe"),
    ] {
        let target = dir.path().join(name);
        fs::copy(&exe, &target)?;
        let mut task = req.clone();
        task.url.push_str(&format!("&test={kind:?}"));
        let proposal = q.external_preview(kind, &target, task.clone())?;
        let expected = if kind == Downloader::Idm {
            vec!["/d", &task.url, "/n", "/f", &task.name]
        } else {
            vec![task.url.as_str()]
        };
        assert_eq!(proposal.arguments(), expected);
        let event = q.handoff(proposal, true)?;
        assert!(event.handed_off);
        assert_eq!(
            claims()[&s],
            vec![format!("{:x}", Sha256::digest(task.url.as_bytes()))]
        );
        let active = receipts();
        assert_eq!(active.len(), 1);
        let row = &active[0];
        assert!(row.ticket > last_ticket);
        assert_eq!(row.host, "127.0.0.1");
        assert_eq!(row.name, task.name);
        assert_eq!(row.pid, event.pid);
        let json = serde_json::to_string(row)?;
        assert!(!json.contains("synthetic"));
        assert!(!json.contains("mode=qa"));
        assert!(!json.contains("zhi-qa-handoff"));
        let foreign = Scope {
            environment: 4,
            ..s
        };
        assert!(q.acknowledge_dispatch(foreign, row.ticket).is_err());
        assert!(q.acknowledge_dispatch(s, last_ticket).is_err());
        assert_eq!(receipts(), active);
        assert!(matches!(
            q.external_preview(kind, &target, task.clone()),
            Err(Error::Conflict)
        ));
        q.acknowledge_dispatch(s, row.ticket)?;
        assert!(claims().is_empty());
        assert!(!q.forget_handoff(s, &task.url)?);
        assert!(receipts().is_empty());
        assert!(q.external_preview(kind, &target, task.clone()).is_ok());
        last_ticket = row.ticket;
        assert_eq!(event.exit_code, Some(0));
        assert_eq!(
            fs::read_to_string(target.with_extension("args"))?,
            expected.join("\n")
        );
        println!(
            "{kind:?}: {} arguments received exactly by isolated test executable",
            expected.len()
        );
    }
    let mut reject = req.clone();
    reject.url = "http://127.0.0.1:9/reject".into();
    let event = q.handoff(q.external_preview(Downloader::Custom, &exe, reject)?, true)?;
    assert_eq!(event.exit_code, Some(9));
    assert!(!event.handed_off);
    assert!(receipts().is_empty());
    assert!(q.list(s)?.is_empty());
    Ok(())
}
