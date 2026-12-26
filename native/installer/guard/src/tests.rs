use super::*;
use serde_json::json;
use tempfile::TempDir;

const E: &str = "Default";
const M: &str = "isolated";

fn runtime(folder: &Path, version: &str) -> Result<Slot> {
    fs::create_dir(folder)?;
    fs::create_dir(folder.join("licenses"))?;
    fs::create_dir(folder.join("locales"))?;
    let mut rows = vec![];
    for name in [
        "zhi5.exe",
        "zhi5.dll",
        "zhi_ui.dll",
        "zhi-bridge.exe",
        "mihomo.exe",
        "libcef.dll",
        "icudtl.dat",
        "resources.pak",
        "locales/zh-CN.pak",
        "licenses/NOTICE.txt",
    ] {
        let f = folder.join(name);
        fs::write(&f, [name, version].join(" "))?;
        rows.push(json!({"path":name, "size":fs::metadata(&f)?.len(), "sha256":digest(&f)?}));
    }
    let m = folder.join(MANIFEST);
    fs::write(
        &m,
        serde_json::to_vec(&json!({
            "version":version, "edition":E, "arch":"x64", "files":rows
        }))?,
    )?;
    Slot::new(version, &digest(&m)?)
}

struct Fixture {
    _base: TempDir,
    root: PathBuf,
    first: PathBuf,
    next: PathBuf,
    uninstall: PathBuf,
    a: Slot,
    b: Slot,
}

impl Fixture {
    fn new() -> Result<Self> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("智 安装");
        let first = temp.path().join("first");
        let next = temp.path().join("next");
        let uninstall = temp.path().join("test-uninstall");
        fs::write(&uninstall, b"fixture only")?;
        let a = runtime(&first, "5.0.0-alpha.1")?;
        let b = runtime(&next, "5.0.0-beta.1")?;
        Ok(Self {
            _base: temp,
            root,
            first,
            next,
            uninstall,
            a,
            b,
        })
    }

    fn open(&self) -> Result<Context<'_>> {
        Context::acquire(&self.root, E, M, true)
    }

    fn first(&self) -> Result<()> {
        self.open()?
            .install(&self.first, &self.uninstall, self.a.clone(), None)
    }

    fn next(&self) -> Result<()> {
        self.open()?.install(
            &self.next,
            &self.uninstall,
            self.b.clone(),
            Some(self.a.clone()),
        )
    }
}

#[test]
fn rejects_foreign_root_and_lock_conflict() -> Result<()> {
    let f = Fixture::new()?;
    fs::create_dir(&f.root)?;
    let unrelated = f.root.join("user-file");
    fs::write(&unrelated, b"unchanged")?;
    assert!(f.first().is_err());
    assert_eq!(fs::read(&unrelated)?, b"unchanged");
    assert!(!f.root.join(LEDGER).exists());
    fs::remove_file(&unrelated)?;
    let lock = f.open()?;
    assert!(f.first().is_err());
    drop(lock);
    f.first()?;
    assert!(Context::acquire(&f.root.join("nested"), E, M, true).is_err());
    assert!(!f.root.join("nested").exists());
    assert!(Context::acquire(&f.root, "Legacy", M, false).is_err());
    assert!(
        run(&[
            "remove",
            f.root.to_str().unwrap(),
            E,
            M,
            "5.0.0-alpha.0",
            "-"
        ]
        .map(String::from))
        .is_err()
    );
    f.a.check(&f.root, E)?;
    assert!(Context::acquire(&f.root, E, "user", false)?.read().is_err());
    assert!(
        f.open()?
            .shortcut(&f.uninstall, &unrelated, &f.a.version)
            .is_err()
    );
    Ok(())
}

#[test]
fn directory_lock_and_verified_delete_preserve_replacements() -> Result<()> {
    let f = Fixture::new()?;
    f.first()?;
    let slot = f.a.path(&f.root);
    let context = f.open()?;
    let moved = f.first.join("moved");
    assert!(fs::rename(&f.root, &moved).is_err());
    let leases = hold_parents(&slot, false)?;
    assert!(fs::rename(&slot, &moved).is_err());
    let sample = slot.join("labels.txt");
    let second = slot.join("edited.txt");
    fs::write(&sample, b"known")?;
    let expected = digest(&sample)?;
    let held = zhi_winfiles::hold_file(&sample, true)?;
    assert!(fs::rename(&sample, &second).is_err());
    assert!(fs::write(&sample, b"other").is_err());
    drop(held);
    fs::rename(&sample, &second)?;
    fs::write(&sample, b"other")?;
    assert!(remove_owned(&sample, &expected).is_err());
    assert_eq!(fs::read(&sample)?, b"other");
    remove_owned(&second, &expected)?;
    assert!(!second.try_exists()?);
    drop(leases);
    context.remove(&f.root.join("unused"))?;
    assert_eq!(fs::read(&sample)?, b"other");
    drop(context);
    fs::rename(&f.root, &moved)?;
    Ok(())
}

#[test]
fn occupied_payload_preflight_and_brief_helper_sharing_conflict() -> Result<()> {
    let f = Fixture::new()?;
    f.first()?;
    let slot = f.a.path(&f.root);
    let context = f.open()?;
    let hold = zhi_winfiles::hold_file(&slot.join("licenses/NOTICE.txt"), false)?;
    assert!(context.remove(&f.root.join("unused")).is_err());
    assert!(!context.read()?.removing);
    f.a.check(&f.root, E)?;
    drop(hold);
    let exe = f.root.join(UNINSTALL);
    let pin = zhi_winfiles::hold_file(&exe, false)?;
    let ticket = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(500));
        drop(pin);
    });
    context.remove(&f.root.join("unused"))?;
    ticket.join().unwrap();
    assert!(!exe.try_exists()? && !f.root.join(LEDGER).try_exists()?);
    Ok(())
}

#[test]
fn interrupted_copy_keeps_active_until_final_verification() -> Result<()> {
    let f = Fixture::new()?;
    f.first()?;
    let root = &f.root;
    {
        let c = f.open()?;
        let mut state = c.read()?;
        state.pending = Some(f.b.clone());
        c.write(&state, false)?;
        let next = f.b.path(root);
        fs::create_dir(&next)?;
        fs::copy(f.next.join("zhi5.exe"), next.join("zhi5.exe"))?;
    }
    assert_eq!(f.open()?.read()?.active.as_ref(), Some(&f.a.version));
    assert!(f.first().is_err());
    assert!(f.open()?.remove(Path::new("-")).is_err());
    f.a.check(root, E)?;
    f.next()?;
    f.b.check(root, E)?;
    assert_eq!(f.open()?.read()?.active.as_ref(), Some(&f.b.version));
    assert!(f.first().is_err());
    let changed = f.a.path(root).join("resources.pak");
    fs::write(&changed, b"changed")?;
    assert!(f.open()?.rollback(f.b.clone(), f.a.clone()).is_err());
    assert_eq!(f.open()?.read()?.active.as_ref(), Some(&f.b.version));
    fs::copy(f.first.join("resources.pak"), &changed)?;
    f.open()?.rollback(f.b.clone(), f.a.clone())?;
    assert_eq!(f.open()?.read()?.active.as_ref(), Some(&f.a.version));
    assert!(f.first().is_err());
    f.next()?;
    assert_eq!(f.open()?.read()?.slots, vec![f.a.clone(), f.b.clone()]);
    Ok(())
}

#[test]
fn modified_owned_file_aborts_deletion_then_preserves_unrelated_files() -> Result<()> {
    let f = Fixture::new()?;
    f.first()?;
    let slot = f.a.path(&f.root);
    let file = slot.join("locales/zh-CN.pak");
    let unknown = slot.join("locales/own.txt");
    fs::write(&file, b"user-replacement")?;
    fs::write(&unknown, b"user-created")?;
    assert!(f.open()?.remove(Path::new("-")).is_err());
    assert!(slot.join("zhi5.exe").is_file());
    assert_eq!(fs::read(&file)?, b"user-replacement");
    fs::copy(f.first.join("locales/zh-CN.pak"), file)?;
    // Model interruption after the verified deletion plan became durable.
    {
        let c = f.open()?;
        let mut state = c.read()?;
        state.removing = true;
        c.write(&state, false)?;
        fs::remove_file(slot.join("zhi5.exe"))?;
    }
    assert!(f.first().is_err());
    f.open()?.remove(Path::new("-"))?;
    assert_eq!(fs::read(unknown)?, b"user-created");
    assert!(!f.root.join(LEDGER).exists());
    assert!(!slot.join("libcef.dll").exists());
    assert!(f.first().is_err());
    Ok(())
}

#[test]
fn different_payload_for_same_version_and_unlisted_file_are_rejected() -> Result<()> {
    let f = Fixture::new()?;
    f.first()?;
    let saved = digest(&f.root.join(LEDGER))?;
    let m = f.first.join(MANIFEST);
    let original = fs::read(&m)?;
    let mut changed = original.clone();
    changed.push(b' ');
    fs::write(&m, changed)?;
    let other = Slot::new(&f.a.version, &digest(&m)?)?;
    assert!(
        f.open()?
            .install(&f.first, &f.uninstall, other, None)
            .is_err()
    );
    fs::write(m, original)?;
    fs::write(f.next.join("foreign.dll"), b"unlisted")?;
    assert!(f.next().is_err());
    assert_eq!(digest(&f.root.join(LEDGER))?, saved);
    f.a.check(&f.root, E)
}

#[test]
fn only_supported_release_versions_can_name_slots() {
    let hash = "f".repeat(64);
    for v in [
        "5.0.0",
        "5.1.9-alpha.0",
        "5.2.3-beta.2",
        "5.65535.65535-rc.15999",
    ] {
        assert!(Slot::new(v, &hash).is_ok());
    }
    for v in [
        "4.0.0",
        "5.0.0-beta",
        "5.0.0-test.1",
        "5.0.0-rc.16000",
        "5.0.0-rc.01",
        "5.0.0-rc.1.2",
        "5.0.0+local",
        "5.65536.1",
    ] {
        assert!(Slot::new(v, &hash).is_err());
    }
}

#[test]
fn same_verified_slot_can_restore_a_missing_uninstaller_but_never_replace_a_foreign_one()
-> Result<()> {
    let f = Fixture::new()?;
    f.first()?;
    f.next()?;
    let exe = f.root.join(UNINSTALL);
    fs::write(&f.uninstall, b"new test helper")?;
    fs::write(&exe, b"foreign")?;
    assert!(f.next().is_err());
    assert_eq!(fs::read(&exe)?, b"foreign");
    fs::remove_file(&exe)?;
    assert!(f.first().is_err());
    assert!(!exe.exists());
    f.next()?;
    assert_eq!(fs::read(&exe)?, b"new test helper");
    {
        let ctx = f.open()?;
        let mut state = ctx.read()?;
        state.removing = true;
        ctx.write(&state, false)?;
    }
    fs::remove_file(&exe)?;
    assert!(f.first().is_err());
    assert!(!exe.exists());
    assert!(f.next().is_err());
    assert_eq!(fs::read(&exe)?, b"new test helper");
    assert!(f.open()?.read()?.removing);
    f.open()?.remove(Path::new("-"))?;
    assert!(!f.root.join(LEDGER).exists());
    Ok(())
}

#[test]
fn upgrade_replaces_only_the_pinned_helper_and_recovers_each_transition() -> Result<()> {
    for transition in ["old", "missing", "new", "foreign"] {
        let f = Fixture::new()?;
        f.first()?;
        let exe = f.root.join(UNINSTALL);
        let old = digest(&exe)?;
        fs::write(&f.uninstall, b"different release guard")?;
        let next = digest(&f.uninstall)?;
        // Keep the old helper open without delete sharing. The payload can
        // finish copying but must not become active before the new guard.
        let held = OpenOptions::new().read(true).share_mode(1).open(&exe)?;
        assert!(f.next().is_err());
        drop(held);
        let pending = f.open()?.read()?;
        assert_eq!(pending.active.as_ref(), Some(&f.a.version));
        assert_eq!(pending.uninstaller, old);
        assert_eq!(pending.uninstaller_pending.as_ref(), Some(&next));
        assert!(f.first().is_err());
        fs::write(&f.uninstall, b"same payload but wrong retry helper")?;
        assert!(f.next().is_err());
        assert_eq!(digest(&exe)?, old);
        fs::write(&f.uninstall, b"different release guard")?;
        match transition {
            "missing" => fs::remove_file(&exe)?,
            "new" => {
                fs::copy(&f.uninstall, &exe)?;
            }
            "foreign" => {
                fs::write(&exe, b"unrelated helper")?;
                assert!(f.next().is_err());
                assert_eq!(fs::read(&exe)?, b"unrelated helper");
                fs::remove_file(&exe)?;
            }
            _ => {}
        }
        f.next()?;
        let installed = f.open()?.read()?;
        assert_eq!(installed.active.as_ref(), Some(&f.b.version));
        assert_eq!(installed.uninstaller, next);
        assert_eq!(digest(&exe)?, next);
        assert!(installed.pending.is_none() && installed.uninstaller_pending.is_none());
        f.open()?.rollback(f.b.clone(), f.a.clone())?;
        assert_eq!(digest(&exe)?, next);
        f.open()?.remove(Path::new("-"))?;
        assert!(!exe.exists());
    }
    Ok(())
}

#[test]
fn live_mode_refuses_a_manually_downgraded_selector_or_a_dangling_helper() -> Result<()> {
    let f = Fixture::new()?;
    let ctx = Context::acquire(&f.root, E, "user", true)?;
    ctx.install(&f.first, &f.uninstall, f.a.clone(), None)?;
    ctx.install(&f.next, &f.uninstall, f.b.clone(), Some(f.a.clone()))?;
    let mut s = ctx.read()?;
    s.active = Some(f.a.version.clone());
    ctx.write(&s, false)?;
    assert!(ctx.read().is_err());
    s.active = Some(f.b.version.clone());
    s.uninstaller_pending = Some("2".repeat(64));
    ctx.write(&s, false)?;
    assert!(ctx.read().is_err());
    assert!(f.a.path(&f.root).join("zhi5.exe").is_file());
    assert!(f.b.path(&f.root).join("zhi5.exe").is_file());
    Ok(())
}

#[test]
fn transient_readers_are_retried_without_clobbering_unrelated_files() -> Result<()> {
    let f = Fixture::new()?;
    f.first()?;
    let ctx = f.open()?;
    let state = ctx.read()?;
    let ledger = f.root.join(LEDGER);
    let hold = zhi_winfiles::hold_file(&ledger, false)?;
    let release = |held: File| {
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(350));
            drop(held);
        })
    };
    let ticket = release(hold);
    ctx.write(&state, false)?;
    ticket.join().unwrap();

    // Readers granting FILE_SHARE_DELETE can still leave a deleted name
    // pending until the last reader has closed its original handle.
    let root = f._base.path();
    let old = root.join("reader.lnk");
    let new = root.join("staged-entry");
    fs::write(&old, b"old shortcut")?;
    fs::write(&new, b"new shortcut")?;
    let before = digest(&old)?;
    let after = digest(&new)?;
    let hold = OpenOptions::new().read(true).share_mode(0x5).open(&old)?;
    let ticket = release(hold);
    publish(root, &new, &old, &after, Some(&before))?;
    ticket.join().unwrap();
    assert_eq!(fs::read(&old)?, b"new shortcut");

    fs::write(&old, b"unrelated")?;
    assert!(publish(root, &new, &old, &after, None).is_err());
    assert_eq!(fs::read(&old)?, b"unrelated");
    fs::write(&ledger, b"replacement metadata")?;
    assert!(ctx.write(&state, false).is_err());
    assert_eq!(fs::read(&ledger)?, b"replacement metadata");
    Ok(())
}

#[test]
fn interrupted_shortcut_write_can_be_resumed_and_user_replacements_are_retained() -> Result<()> {
    // No shell calls, registry operations, or real Start Menu paths.
    let f = Fixture::new()?;
    let ctx = Context::acquire(&f.root, E, "user", true)?;
    ctx.install(&f.first, &f.uninstall, f.a.clone(), None)?;
    let src = f._base.path().join("synthetic");
    let dst = f._base.path().join("智浏览器.lnk");
    fs::write(&src, b"mock entry A")?;
    fs::write(&dst, b"unrelated")?;
    assert!(ctx.shortcut(&src, &dst, &f.a.version).is_err());
    assert_eq!(fs::read(&dst)?, b"unrelated");
    fs::remove_file(&dst)?;
    ctx.shortcut(&src, &dst, &f.a.version)?;
    let mut state = ctx.read()?;
    fs::write(&src, b"mock entry B")?;
    state.link_pending = Some(digest(&src)?);
    ctx.write(&state, false)?;
    fs::copy(&src, &dst)?;
    fs::write(&src, b"mock entry C")?;
    ctx.shortcut(&src, &dst, &f.a.version)?;
    assert_eq!(fs::read(&dst)?, b"mock entry C");
    assert!(ctx.read()?.link_pending.is_none());
    fs::write(&dst, b"user replacement")?;
    ctx.remove(&dst)?;
    assert_eq!(fs::read(&dst)?, b"user replacement");
    Ok(())
}

#[test]
fn unified_upgrade_retires_only_old_manifest_files() -> Result<()> {
    let f = Fixture::new()?;
    let c = Context::acquire(&f.root, E, "user", true)?;
    c.install(&f.first, &f.uninstall, f.a.clone(), None)?;
    let menu = f.first.with_file_name("智浏览器.lnk");
    let desktop = f.first.with_file_name("desk").join("智浏览器.lnk");
    fs::create_dir(desktop.parent().unwrap())?;
    let source = f.first.with_file_name("source.lnk");
    fs::write(&source, b"first")?;
    c.shortcut(&source, &menu, &f.a.version)?;
    fs::copy(&menu, &desktop)?;
    let old = f.a.path(&f.root);
    let note = old.join("user-notes.txt");
    c.install(&f.next, &f.uninstall, f.b.clone(), Some(f.a.clone()))?;
    fs::write(&note, b"private")?;
    fs::write(&source, b"second")?;
    c.refresh_desktop(&desktop, Some(&source))?;
    c.shortcut(&source, &menu, &f.b.version)?;
    assert_eq!(fs::read(&desktop)?, b"second");
    assert!(c.retire_old(&f.a, &menu).is_err());
    fs::write(&menu, b"unowned")?;
    assert!(c.retire_old(&f.b, &menu).is_err());
    assert!(old.join("zhi5.exe").exists());
    fs::copy(&source, &menu)?;
    let busy = File::options()
        .read(true)
        .share_mode(1)
        .open(old.join("zhi_ui.dll"))?;
    assert!(c.retire_old(&f.b, &menu).is_err());
    assert!(old.join("zhi5.exe").exists());
    assert_eq!(c.read()?.slots.len(), 2);
    drop(busy);
    c.retire_old(&f.b, &menu)?;
    c.retire_old(&f.b, &menu)?;
    assert_eq!(c.read()?.slots, vec![f.b.clone()]);
    assert!(!old.join("zhi5.exe").exists());
    assert_eq!(fs::read(&note)?, b"private");
    f.b.check(&f.root, E)?;
    fs::write(&desktop, b"custom shortcut")?;
    c.refresh_desktop(&desktop, None)?;
    assert_eq!(fs::read(&desktop)?, b"custom shortcut");
    Ok(())
}
