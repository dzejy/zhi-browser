#[path = "../../../tests/support/png.rs"]
mod synthetic;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use zhi_data::{Record, Scope, Store};
use zhi_recovery_qa::{
    Decision, Error, Launch, Manager, Manifest, Offer, Release, Result, keypair,
};

const S: Scope = Scope {
    workspace: 7,
    environment: 31,
};
fn package(root: &Path, number: u64) -> Result<(Release, PathBuf)> {
    let dir = root.join(format!("测试包 {number}"));
    fs::create_dir_all(dir.join("runtime"))?;
    let (program, version) = if number == 1 {
        (env!("CARGO_BIN_EXE_fixture_a"), "5.0.1-qa-a")
    } else {
        (env!("CARGO_BIN_EXE_fixture_b"), "5.0.2-qa-b")
    };
    fs::copy(program, dir.join("zhi-qa.exe"))?;
    fs::write(dir.join("runtime/engine.pak"), version)?;
    Ok((
        Release {
            sequence: number,
            version: version.into(),
            program: "zhi-qa.exe".into(),
            engine: "runtime/engine.pak".into(),
        },
        dir,
    ))
}
fn seed(manager: &Manager) -> Result<()> {
    let root = manager.seed();
    let mut db = Store::open(&root)?;
    db.save_state(r#"{"profile":"isolated-qa"}"#)?;
    db.save(&Record {
        scope: S,
        title: "旧资料".into(),
        body: "合成无隐私".into(),
        ..Default::default()
    })?;
    fs::create_dir(root.join("attachments"))?;
    fs::write(root.join("attachments/报价.csv"), b"v1,qa")?;
    Ok(())
}
fn boot(app: &Launch) -> Result<()> {
    let status = Command::new(&app.exe).arg(&app.profile).status()?;
    if !status.success()
        || fs::read_to_string(app.profile.join("fixture-ready"))? != app.release.version
    {
        return Err(Error::Boot);
    }
    Ok(())
}
fn time() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

#[test]
fn wrong_key_channel_arch_version_deadline_space_and_paths() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let (release, package) = package(root, 1)?;
    let signer = keypair()?;
    let pinned = signer.verifying_key();
    let manager = Manager::create(&root.join("isolated"), pinned)?;
    seed(&manager)?;
    let now = time();
    let offer = Offer::prepare(&signer, &package, release.clone(), now, 120)?;
    let raw = offer.verify(&pinned, now, 0, &package)?;
    assert!(matches!(
        offer.verify(&pinned, now, 1, &package),
        Err(Error::Downgrade)
    ));
    assert!(matches!(
        offer.verify(&pinned, now + 121, 0, &package),
        Err(Error::Expired)
    ));
    assert!(matches!(
        offer.verify(&pinned, now - 1, 0, &package),
        Err(Error::Expired)
    ));
    assert!(matches!(
        offer.verify(&keypair()?.verifying_key(), now, 0, &package),
        Err(Error::Signature)
    ));
    let mut invalid = offer.clone();
    invalid.signature[15] ^= 1;
    assert!(matches!(
        manager.prepare(&package, &invalid, now, None),
        Err(Error::Signature)
    ));
    let mut invalid = offer.clone();
    invalid.message.push(' ');
    assert!(matches!(
        manager.prepare(&package, &invalid, now, None),
        Err(Error::Signature)
    ));
    for mutate in [
        (|m: &mut Manifest| m.channel = "production".into()) as fn(&mut Manifest),
        |m| m.target = "arm32".into(),
        |m| m.origin = "external".into(),
        |m| m.release.program = "../zhi-qa.exe".into(),
        |m| m.release.version = "4.0.0".into(),
    ] {
        let mut changed = raw.clone();
        mutate(&mut changed);
        let invalid = Offer::sign(&signer, &changed)?;
        assert!(matches!(
            manager.prepare(&package, &invalid, now, None),
            Err(Error::Target)
        ));
    }
    assert!(matches!(
        manager.prepare(&package, &offer, now, Some(32)),
        Err(Error::Space)
    ));
    fs::write(package.join("unlisted.dll"), b"extra file")?;
    assert!(matches!(
        manager.prepare(&package, &offer, now, None),
        Err(Error::Integrity)
    ));
    fs::remove_file(package.join("unlisted.dll"))?;
    fs::write(package.join("runtime/engine.pak"), b"damaged")?;
    assert!(matches!(
        manager.prepare(&package, &offer, now, None),
        Err(Error::Integrity)
    ));
    assert_eq!(manager.high_watermark()?, 0);
    assert!(!manager.has_pending()?);
    println!(
        "Ed25519, rejected other key, metadata/signature changes, expired/not-yet-valid, replay, wrong origin/target, 32-byte quota, unexpected DLL and damaged runtime"
    );
    Ok(())
}

#[test]
fn policy_revocation_blocks_automatic_rollback_to_a_less_restricted_profile() -> Result<()> {
    use zhi_data::HistoryRule;
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let (old, a) = package(root, 1)?;
    let (new, b) = package(root, 2)?;
    let signer = keypair()?;
    let manager = Manager::create(&root.join("isolated"), signer.verifying_key())?;
    seed(&manager)?;
    let now = time();
    let first_offer = Offer::prepare(&signer, &a, old, now, 3600)?;
    let next_offer = Offer::prepare(&signer, &b, new, now, 3600)?;
    manager.prepare(&a, &first_offer, now, None)?;
    let first = manager.trial(now, boot)?;
    manager.prepare(&b, &next_offer, now, None)?;
    let second = manager.trial(now, boot)?;
    let previous = Store::read_only(&first.profile)?.verification()?;
    let mut db = Store::open(&second.profile)?;
    db.exclude_site(S, "example.test", true)?;
    db.set_history_rule(
        S,
        "",
        HistoryRule::default(),
        HistoryRule {
            days: 7,
            bytes: 4096,
        },
    )?;
    let image = db.save_screenshot(
        &Record {
            scope: S,
            title: "新版本截图".into(),
            ..Default::default()
        },
        &synthetic::sample(),
    )?;
    assert!(db.verification()?.erase_epoch > previous.erase_epoch);
    drop(db);
    fs::write(
        second.app.join("runtime/engine.pak"),
        b"private staged damage",
    )?;
    assert_eq!(manager.recover(now)?, Decision::Offline);
    assert_eq!(manager.recover(now)?, Decision::Offline);
    let review = Store::read_only(&second.profile)?.history_review(S, "", 0)?;
    assert_eq!(review.excluded_sites, ["example.test"]);
    assert_eq!(review.rule.days, 7);
    assert_eq!(
        Store::read_only(&second.profile)?.screenshot(S, image.id, image.version)?,
        Some(synthetic::sample())
    );
    assert_eq!(
        Store::read_only(&first.profile)?.verification()?.sha256,
        previous.sha256
    );
    Ok(())
}

#[test]
fn two_real_processes_stage_kill_trial_fail_rollback_and_offline_export() -> Result<()> {
    let temp = tempfile::Builder::new()
        .prefix("zhi-r9-独立 资料-")
        .tempdir()?;
    let root = temp.path();
    let (old, a) = package(root, 1)?;
    let (new, b) = package(root, 2)?;
    let signer = keypair()?;
    let manager = Manager::create(&root.join("isolated"), signer.verifying_key())?;
    seed(&manager)?;
    let now = time();
    let offer_a = Offer::prepare(&signer, &a, old.clone(), now, 3600)?;
    let offer_b = Offer::prepare(&signer, &b, new.clone(), now, 3600)?;
    let seed = Store::read_only(manager.seed())?.verification()?;
    let first = manager.prepare(&a, &offer_a, now, None)?;
    assert_eq!(manager.trial(now, boot)?, first);
    assert_eq!(manager.recover(now)?, Decision::Trusted(first.clone()));
    println!("first trusted boot {}", first.release.version);
    let holding = manager.prepare(&b, &offer_b, now, None)?;
    let mut child = Command::new(&holding.exe)
        .arg(&holding.profile)
        .arg("hold")
        .spawn()?;
    let start = Instant::now();
    while !holding.profile.join("fixture-ready").exists()
        && start.elapsed() < Duration::from_secs(15)
    {
        if let Some(code) = child.try_wait()? {
            panic!("unexpected fixture exit {code}")
        }
        thread::sleep(Duration::from_millis(10))
    }
    child.kill()?;
    let status = child.wait()?;
    assert!(!status.success() && holding.profile.join("fixture-ready").exists());
    assert!(manager.has_pending()?);
    assert_eq!(manager.recover(now)?, Decision::Trusted(first.clone()));
    assert!(!manager.has_pending()?);
    assert_eq!(
        Store::read_only(&holding.profile)?
            .search(S, None, "qa-b", 10)?
            .len(),
        1
    );
    println!(
        "killed only the staged v2 process after its first database write, v1 remained selected, candidate copy recoverable"
    );

    let altered = manager.prepare(&b, &offer_b, now, None)?;
    fs::remove_file(altered.profile.join("attachments/报价.csv"))?;
    assert!(matches!(
        manager.trial(now, |_| panic!("unverified launch")),
        Err(Error::Changed)
    ));
    let _stale = manager.prepare(&b, &offer_b, now, None)?;
    Store::open(&first.profile)?.save(&Record {
        scope: S,
        title: "预演后的编辑".into(),
        ..Default::default()
    })?;
    assert!(matches!(
        manager.trial(now, |_| panic!("stale launch")),
        Err(Error::Changed)
    ));
    assert_eq!(manager.recover(now)?, Decision::Trusted(first.clone()));
    let failed = manager.prepare(&b, &offer_b, now, None)?;
    let result = manager.trial(now, |p| {
        let status = Command::new(&p.exe).arg(&p.profile).arg("bad").status()?;
        assert_eq!(status.code(), Some(71));
        Err(Error::Boot)
    });
    assert!(matches!(result, Err(Error::Boot)));
    assert!(matches!(manager.trial(now, boot), Err(Error::Missing)));
    assert!(manager.failed_profiles()?.contains(&failed.profile));
    assert_eq!(manager.recover(now)?, Decision::Trusted(first.clone()));
    boot(&first)?;
    println!(
        "missing attachment and stale source blocked before launch, exit 71 did not cause a launch loop, trusted v1 booted again"
    );

    let second = manager.prepare(&b, &offer_b, now, None)?;
    assert_eq!(manager.trial(now, boot)?, second);
    assert_eq!(manager.high_watermark()?, 2);
    assert_eq!(manager.recover(now)?, Decision::Trusted(second.clone()));
    assert_ne!(first.profile, second.profile);
    Store::open(&second.profile)?.save(&Record {
        scope: S,
        title: "新增可导出".into(),
        ..Default::default()
    })?;
    fs::write(second.app.join("runtime/engine.pak"), b"bad runtime")?;
    assert_eq!(manager.recover(now)?, Decision::RolledBack(first.clone()));
    assert!(matches!(
        manager.prepare(&a, &offer_a, now, None),
        Err(Error::Downgrade)
    ));
    boot(&first)?;
    assert!(
        Store::read_only(&first.profile)?
            .search(S, None, "新增可导出", 10)?
            .is_empty()
    );
    fs::write(&first.exe, b"corrupted binary")?;
    assert_eq!(manager.recover(now)?, Decision::Offline);
    let exported = root.join("offline.json");
    let mut rescue = Store::read_only(&second.profile)?;
    assert!(rescue.save_state("{}").is_err());
    let count = rescue.export(S, &exported)?;
    assert!(fs::read_to_string(exported)?.contains("新增可导出"));
    assert_eq!(
        Store::read_only(manager.seed())?.verification()?.sha256,
        seed.sha256
    );
    println!(
        "promoted {}, damaged runtime reverted to validated v1 and its original profile, replay refused, neither trusted => offline export of {count} records, seed unchanged",
        second.release.version
    );
    Ok(())
}

#[test]
fn incompatible_deletion_epoch_and_untrusted_journal_fail_offline() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let (old, a) = package(root, 1)?;
    let (new, b) = package(root, 2)?;
    let signer = keypair()?;
    let manager = Manager::create(&root.join("app"), signer.verifying_key())?;
    seed(&manager)?;
    let now = time();
    for (release, package) in [(old, a), (new, b)] {
        let offer = Offer::prepare(&signer, &package, release, now, 60)?;
        manager.prepare(&package, &offer, now, None)?;
        manager.trial(now, boot)?;
    }
    let Decision::Trusted(active) = manager.recover(now)? else {
        panic!("missing active")
    };
    let mut library = Store::open(&active.profile)?;
    let selected = &library.search(S, None, "旧资料", 1)?[0];
    library.delete(S, selected.id, selected.version)?;
    drop(library);
    fs::write(active.exe, b"broken")?;
    assert_eq!(manager.recover(now)?, Decision::Offline);
    fs::write(root.join("app/cohorts.json"), b"damaged journal")?;
    assert_eq!(manager.recover(now)?, Decision::Offline);
    println!("no silent fallback to a copy predating deletion, corrupt journal blocked");
    Ok(())
}
