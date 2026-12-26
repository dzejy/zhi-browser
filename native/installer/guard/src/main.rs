#![forbid(unsafe_code)]
//! Per-user installer. No shell execution, elevation, recursive deletion or
//! access to browser profiles. All program files live in immutable version slots.
mod package;
#[cfg(test)]
mod tests;

use package::{
    MANIFEST, Package, check_path, digest, hold_parents, present, publish, remove_empty,
    remove_owned, small, valid_hash,
};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::cell::Cell;
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use tempfile::NamedTempFile;

const LEDGER: &str = ".zhi-install.json";
const LOCK: &str = ".zhi-install.lock";
const UNINSTALL: &str = "Uninstall.exe";

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn ensure(ok: bool, reason: &'static str) -> Result<()> {
    if !ok {
        return Err(reason.into());
    }
    Ok(())
}

#[derive(Clone, Deserialize, Serialize, Debug, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
struct Slot {
    version: String,
    sha256: String,
}

impl Slot {
    fn new(version: &str, sha256: &str) -> Result<Self> {
        let slot = Self {
            version: version.into(),
            sha256: sha256.into(),
        };
        slot.validate()?;
        Ok(slot)
    }

    fn validate(&self) -> Result<Version> {
        let v = Version::parse(&self.version)?;
        let prerelease = v.pre.is_empty()
            || v.pre.as_str().split_once('.').is_some_and(|(stage, n)| {
                matches!(stage, "alpha" | "beta" | "rc")
                    && n.parse::<u16>()
                        .is_ok_and(|index| index <= 15_999 && index.to_string() == n)
            });
        ensure(
            v.major == 5
                && v.minor <= 65_535
                && v.patch <= 65_535
                && prerelease
                && v.build.is_empty()
                && self.version.len() <= 48
                && self.version == v.to_string()
                && valid_hash(&self.sha256),
            "invalid release identity",
        )?;
        Ok(v)
    }

    fn path(&self, root: &Path) -> PathBuf {
        root.join("versions").join(&self.version)
    }

    fn check(&self, root: &Path, edition: &str) -> Result<()> {
        let dir = self.path(root);
        Package::read(&dir, edition, self)?.check(&dir, false, false)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct State {
    schema: u32,
    root: PathBuf,
    edition: String,
    mode: String,
    uninstaller: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    uninstaller_pending: Option<String>,
    link: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    link_pending: Option<String>,
    slots: Vec<Slot>,
    active: Option<String>,
    pending: Option<Slot>,
    removing: bool,
}

struct Context<'a> {
    root: &'a Path,
    edition: &'a str,
    mode: &'a str,
    _lock: File,
    _parents: Vec<File>,
    accepted_ledger: Cell<Option<[u8; 32]>>,
}

fn valid_edition(edition: &str) -> Result<()> {
    ensure(edition == "Default", "安装包身份不匹配")
}

/// NSIS starts the actual uninstaller from a private copy. On small
/// packages its parent can still briefly hold the original executable.
/// Retry only transient Windows sharing failures, always reopening and
/// verifying the same digest. A changed file is never retired.
fn remove_uninstaller(path: &Path, expected: &str) -> Result<()> {
    use std::time::{Duration, Instant};
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        match remove_owned(path, expected) {
            Err(e)
                if Instant::now() < deadline
                    && e.downcast_ref::<std::io::Error>()
                        .is_some_and(|io| matches!(io.raw_os_error(), Some(5 | 32 | 33))) =>
            {
                std::thread::sleep(Duration::from_millis(80));
            }
            other => return other,
        }
    }
}

impl<'a> Context<'a> {
    fn acquire(root: &'a Path, edition: &'a str, mode: &'a str, create: bool) -> Result<Self> {
        valid_edition(edition)?;
        ensure(matches!(mode, "isolated" | "user"), "unknown mode")?;
        check_path(root)?;
        ensure(
            root.components().count() >= 3 && root.as_os_str().encode_wide().count() <= 160,
            "select a dedicated local installation directory",
        )?;
        ensure(
            !root.to_string_lossy().contains('%'),
            "shell placeholders are not supported",
        )?;
        for parent in root.ancestors().skip(1) {
            ensure(!parent.join(LEDGER).try_exists()?, "nested installation")?;
        }
        if let Some(local) = env::var_os("LOCALAPPDATA") {
            let local = PathBuf::from(local);
            let protected = local.join("ZhiBrowser5");
            let normalized = |p: &Path| PathBuf::from(p.to_string_lossy().to_uppercase());
            let target = normalized(root);
            let profile = normalized(&protected);
            ensure(
                !target.starts_with(&profile) && !profile.starts_with(&target),
                "application and user data must be separate",
            )?;
            if mode == "isolated" {
                let programs = local.join("Programs");
                ensure(
                    !target.starts_with(normalized(&programs)),
                    "isolated path required",
                )?;
            }
        }
        let parents = hold_parents(root, create)?;
        check_path(root)?;
        let lock = root.join(LOCK);
        // FILE_FLAG_DELETE_ON_CLOSE. A preexisting file is never opened for writing.
        let file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .share_mode(0)
            .custom_flags(0x0400_0000)
            .open(lock)?;
        Ok(Self {
            root,
            edition,
            mode,
            _lock: file,
            _parents: parents,
            accepted_ledger: Cell::new(None),
        })
    }

    fn read(&self) -> Result<State> {
        let bytes = small(&self.root.join(LEDGER))?;
        let state: State = serde_json::from_slice(&bytes)?;
        ensure(
            state.schema == 1
                && state.root == self.root
                && state.edition == self.edition
                && state.mode == self.mode
                && valid_hash(&state.uninstaller)
                && state.uninstaller_pending.as_ref().is_none_or(|next| {
                    state.pending.is_some() && next != &state.uninstaller && valid_hash(next)
                })
                && !(state.removing && state.pending.is_some())
                && state.link.as_deref().is_none_or(valid_hash)
                && state.link_pending.as_deref().is_none_or(valid_hash)
                && (self.mode == "user" || (state.link.is_none() && state.link_pending.is_none())),
            "安装目录属于其他程序或安装记录已变更。",
        )?;
        let mut last = None;
        for s in state.slots.iter().chain(state.pending.iter()) {
            let v = s.validate()?;
            ensure(
                last.as_ref().is_none_or(|p| *p < v),
                "invalid release history",
            )?;
            last = Some(v);
        }
        ensure(
            (state.active.is_none() && state.slots.is_empty() && state.pending.is_some())
                || state
                    .slots
                    .iter()
                    .rev()
                    .take(if self.mode == "isolated" { 2 } else { 1 })
                    .any(|s| Some(&s.version) == state.active.as_ref()),
            "invalid active slot",
        )?;
        self.accepted_ledger
            .set(Some(Sha256::digest(&bytes).into()));
        Ok(state)
    }

    fn write(&self, state: &State, first: bool) -> Result<()> {
        let p = self.root.join(LEDGER);
        let previous = self.accepted_ledger.get();
        ensure(
            first == previous.is_none(),
            "installation ledger not verified",
        )?;
        let mut tmp = NamedTempFile::new_in(self.root)?;
        let bytes = serde_json::to_vec_pretty(state)?;
        tmp.write_all(&bytes)?;
        tmp.as_file().sync_all()?;
        package::persist(tmp, &p, previous, false)?;
        self.accepted_ledger
            .set(Some(Sha256::digest(&bytes).into()));
        Ok(())
    }

    fn new_state(&self, uninstaller: &Path, slot: &Slot) -> Result<State> {
        for child in fs::read_dir(self.root)? {
            ensure(child?.file_name() == LOCK, "请选择空目录。")?;
        }
        Ok(State {
            schema: 1,
            edition: self.edition.to_owned(),
            mode: self.mode.to_owned(),
            root: self.root.to_owned(),
            uninstaller: digest(uninstaller)?,
            uninstaller_pending: None,
            link: None,
            link_pending: None,
            slots: vec![],
            active: None,
            pending: Some(slot.clone()),
            removing: false,
        })
    }

    fn install(
        &self,
        src: &Path,
        uninstaller: &Path,
        slot: Slot,
        previous: Option<Slot>,
    ) -> Result<()> {
        let p = Package::read(src, self.edition, &slot)?;
        p.check(src, false, false)?;
        let dest = slot.path(self.root);
        p.fit(&dest)?;
        let fresh = !present(&self.root.join(LEDGER))?;
        let mut state = if fresh {
            self.new_state(uninstaller, &slot)?
        } else {
            self.read()?
        };
        let current = state.slots.last();
        let exe = self.root.join(UNINSTALL);
        if !fresh && present(&exe)? {
            let installed = digest(&exe)?;
            ensure(
                installed == state.uninstaller
                    || state.uninstaller_pending.as_ref() == Some(&installed),
                "uninstaller identity",
            )?;
        }
        if let Some(expected) = &state.uninstaller_pending {
            ensure(
                *expected == digest(uninstaller)?,
                "resume with the original upgrade package",
            )?;
        }
        if state.removing {
            // Recovery after an interruption between deleting Uninstall.exe
            // and deleting the ledger. A matching installer may replace the
            // missing helper only. Never restart, cancel, or finish a user's
            // partial removal just because they launched an installer.
            if current == Some(&slot) && state.pending.is_none() && !present(&exe)? {
                self.restore_uninstaller(&mut state, uninstaller, &exe)?;
                return Err("Uninstall.exe restored. Finish the interrupted removal first.".into());
            }
            return Err("uninstall in progress".into());
        }
        match current {
            Some(old) if old == &slot => {
                ensure(state.pending.is_none(), "finish pending upgrade first")?;
            }
            Some(old) => {
                ensure(
                    slot.validate()? > old.validate()?,
                    "不允许降级或覆盖同版本的不同构建。",
                )?;
                if let Some(expected) = previous {
                    ensure(old == &expected, "升级所需的前版与当前安装不一致。")?;
                }
                old.check(self.root, self.edition)?;
            }
            None => {}
        }
        if let Some(pending) = &state.pending {
            ensure(pending == &slot, "finish pending installation first")?;
        } else if current != Some(&slot) {
            ensure(!present(&dest)?, "version already occupied")?;
            state.pending = Some(slot.clone());
            self.write(&state, false)?;
        }
        if fresh {
            self.write(&state, true)?;
        }
        if state.uninstaller_pending.is_none() && !present(&exe)? {
            self.restore_uninstaller(&mut state, uninstaller, &exe)?;
        }
        let versions = self.root.join("versions");
        let _versions = hold_parents(&versions, true)?;
        p.install(src, &dest, self.root)?;
        if state.pending.is_some() {
            self.upgrade_uninstaller(&mut state, uninstaller, &exe)?;
        }
        ensure(digest(&exe)? == state.uninstaller, "uninstaller identity")?;
        if let Some(done) = state.pending.take() {
            state.slots.push(done);
        }
        state.active = Some(slot.version);
        self.write(&state, false)
    }

    /// A new version also needs its own uninstall guard. Persist the paired
    /// identities *before* changing any file. Recovery then accepts exactly
    /// the old helper, the named new helper or an interrupted publication.
    fn upgrade_uninstaller(&self, state: &mut State, from: &Path, to: &Path) -> Result<()> {
        let next = digest(from)?;
        if state.uninstaller == next {
            ensure(
                state.uninstaller_pending.is_none(),
                "upgrade helper changed",
            )?;
            return Ok(());
        }
        if let Some(expected) = &state.uninstaller_pending {
            ensure(expected == &next, "upgrade helper changed")?;
        } else {
            state.uninstaller_pending = Some(next.clone());
            self.write(state, false)?;
        }
        let installed = if present(to)? {
            Some(digest(to)?)
        } else {
            None
        };
        if installed.as_ref() != Some(&next) {
            ensure(
                installed
                    .as_ref()
                    .is_none_or(|hash| hash == &state.uninstaller),
                "uninstaller identity",
            )?;
            publish(self.root, from, to, &next, installed.as_deref())?;
        }
        ensure(digest(to)? == next, "changed upgrade helper")?;
        state.uninstaller = next;
        state.uninstaller_pending = None;
        Ok(())
    }

    fn restore_uninstaller(&self, state: &mut State, from: &Path, to: &Path) -> Result<()> {
        ensure(!present(to)?, "uninstaller already present")?;
        let hash = digest(from)?;
        if hash != state.uninstaller {
            // An upgrade may still have had the previous slot's helper.
            // Retain the new identity before publishing a new file.
            state.uninstaller = hash;
            self.write(state, false)?;
        }
        publish(self.root, from, to, &state.uninstaller, None)
    }

    // Deliberately unavailable for a live profile. Synthetic profile
    // compatibility and trust failures are exercised by data/qa/recovery.
    fn rollback(&self, slot: Slot, old: Slot) -> Result<()> {
        let mut state = self.read()?;
        ensure(
            self.mode == "isolated"
                && !state.removing
                && state.pending.is_none()
                && state.slots.last() == Some(&slot)
                && state.active.as_ref() == Some(&slot.version)
                && state.slots.iter().rev().nth(1) == Some(&old),
            "unapproved rollback",
        )?;
        old.check(self.root, self.edition)?;
        state.active = Some(old.version);
        self.write(&state, false)
    }

    fn check_link(&self, path: &Path) -> Result<()> {
        let expected = "智浏览器.lnk";
        ensure(
            self.mode == "user" && path.file_name().and_then(|x| x.to_str()) == Some(expected),
            "shortcut identity",
        )?;
        check_path(path)
    }

    fn shortcut(&self, from: &Path, to: &Path, version: &str) -> Result<()> {
        self.check_link(to)?;
        let mut state = self.read()?;
        ensure(
            !state.removing && state.pending.is_none() && state.active.as_deref() == Some(version),
            "version changed before shortcut",
        )?;
        let prior = if present(to)? {
            let current = digest(to)?;
            ensure(
                state.link.as_ref() == Some(&current)
                    || state.link_pending.as_ref() == Some(&current),
                "开始菜单中已存在同名快捷方式。",
            )?;
            Some(current)
        } else {
            None
        };
        let hash = digest(from)?;
        if prior.as_ref() != Some(&hash) {
            state.link = prior;
            state.link_pending = Some(hash.clone());
            self.write(&state, false)?;
            publish(
                to.parent().ok_or("shortcut folder")?,
                from,
                to,
                &hash,
                state.link.as_deref(),
            )?;
        }
        ensure(digest(to)? == hash, "shortcut was changed")?;
        state.link = Some(hash);
        state.link_pending = None;
        self.write(&state, false)
    }

    // Only maintain a desktop copy of our own start menu link. A renamed,
    // customized or independently created shortcut belongs to the user.
    fn refresh_desktop(&self, path: &Path, source: Option<&Path>) -> Result<()> {
        self.check_link(path)?;
        let state = self.read()?;
        if let Some(prior) = &state.link
            && present(path)?
            && digest(path)? == *prior
        {
            if let Some(from) = source {
                let hash = digest(from)?;
                if hash != *prior {
                    publish(
                        path.parent().ok_or("desktop")?,
                        from,
                        path,
                        &hash,
                        Some(prior),
                    )?;
                }
            } else {
                remove_owned(path, prior)?;
            }
        }
        Ok(())
    }

    // Run only after the new program, its registration and shortcuts have
    // been verified. Test installations retain the rollback exercise.
    fn retire_old(&self, active: &Slot, menu: &Path) -> Result<()> {
        self.check_link(menu)?;
        let mut state = self.read()?;
        ensure(
            !state.removing
                && state.pending.is_none()
                && state.link_pending.is_none()
                && state.uninstaller_pending.is_none()
                && state.active.as_ref() == Some(&active.version)
                && state.slots.last() == Some(active)
                && state.link.as_ref() == Some(&digest(menu)?)
                && state.uninstaller == digest(&self.root.join(UNINSTALL))?,
            "incomplete installation",
        )?;
        if state.slots.len() == 1 {
            return Ok(());
        }
        active.check(self.root, self.edition)?;
        let mut deferred = false;
        for index in (0..state.slots.len() - 1).rev() {
            let slot = &state.slots[index];
            let dir = slot.path(self.root);
            // The manifest is deleted last. An interrupted cleanup can
            // resume without guessing the identity of any remaining file.
            let retire = || -> Result<()> {
                if present(&dir.join(MANIFEST))? {
                    let pkg = Package::read(&dir, self.edition, slot)?;
                    pkg.verify_removal(&dir, true)?;
                    pkg.remove(&dir)?;
                }
                ensure(!present(&dir.join("zhi5.exe"))?, "old executable remains")
            };
            if let Err(err) = retire() {
                eprintln!("{} retained: {err}", slot.version);
                deferred = true;
                continue;
            }
            state.slots.remove(index);
            self.write(&state, false)?;
        }
        ensure(!deferred, "部分旧文件正在使用或已变更，已保留。")
    }

    fn remove(&self, shortcut: &Path) -> Result<()> {
        let mut state = self.read()?;
        ensure(
            state.pending.is_none(),
            "finish interrupted installation first",
        )?;
        let uninstaller = self.root.join(UNINSTALL);
        ensure(
            digest(&uninstaller)? == state.uninstaller,
            "uninstaller changed",
        )?;
        let mut packages = vec![];
        for slot in &state.slots {
            let path = slot.path(self.root);
            if state.removing && !present(&path.join(MANIFEST))? {
                continue;
            }
            let p = Package::read(&path, self.edition, slot)?;
            p.verify_removal(&path, state.removing)?;
            packages.push((path, p));
        }
        if state.link.is_some() || state.link_pending.is_some() {
            self.check_link(shortcut)?;
        }
        state.removing = true;
        self.write(&state, false)?;
        let removal_ledger = format!("{:x}", Sha256::digest(serde_json::to_vec_pretty(&state)?));
        for (path, p) in packages.into_iter().rev() {
            p.remove(&path)?;
        }
        remove_empty(&self.root.join("versions"))?;
        if (state.link.is_some() || state.link_pending.is_some()) && present(shortcut)? {
            let current = digest(shortcut)?;
            if state.link.as_ref() == Some(&current)
                || state.link_pending.as_ref() == Some(&current)
            {
                remove_owned(shortcut, &current)?;
            }
        }
        remove_uninstaller(&uninstaller, &state.uninstaller)?;
        remove_owned(&self.root.join(LEDGER), &removal_ledger)?;
        Ok(())
    }
}

fn run(args: &[String]) -> Result<()> {
    let words = args.iter().map(String::as_str).collect::<Vec<_>>();
    match words.as_slice() {
        ["check", folder, edition, version, sha] => {
            valid_edition(edition)?;
            let slot = Slot::new(version, sha)?;
            let path = Path::new(folder);
            Package::read(path, edition, &slot)?.check(path, false, false)
        }
        [
            "install",
            root,
            edition,
            mode,
            version,
            sha,
            prior,
            prior_hash,
            src,
            uninstall,
        ] => {
            let slot = Slot::new(version, sha)?;
            let old = match (*prior, *prior_hash) {
                ("-", "-") => None,
                _ => Some(Slot::new(prior, prior_hash)?),
            };
            if let Some(previous) = &old {
                ensure(
                    previous.validate()? < slot.validate()?,
                    "invalid previous version",
                )?;
            }
            Context::acquire(Path::new(root), edition, mode, true)?.install(
                Path::new(src),
                Path::new(uninstall),
                slot,
                old,
            )
        }
        [
            "rollback",
            root,
            edition,
            mode,
            version,
            sha,
            prior,
            prior_hash,
        ] => Context::acquire(Path::new(root), edition, mode, false)?
            .rollback(Slot::new(version, sha)?, Slot::new(prior, prior_hash)?),
        ["retire", root, edition, "user", version, sha, menu] => {
            Context::acquire(Path::new(root), edition, "user", false)?
                .retire_old(&Slot::new(version, sha)?, Path::new(menu))
        }
        ["link", root, edition, "user", version, src, dest, desktop] => {
            let c = Context::acquire(Path::new(root), edition, "user", false)?;
            let state = c.read()?;
            ensure(
                !state.removing
                    && state.pending.is_none()
                    && state.active.as_deref() == Some(version),
                "version changed before shortcut",
            )?;
            c.refresh_desktop(Path::new(desktop), Some(Path::new(src)))?;
            c.shortcut(Path::new(src), Path::new(dest), version)
        }
        ["link", root, edition, mode, version, src, dest] => {
            Context::acquire(Path::new(root), edition, mode, false)?.shortcut(
                Path::new(src),
                Path::new(dest),
                version,
            )
        }
        ["remove", root, edition, mode, version, dest, extra @ ..] if extra.len() <= 1 => {
            let context = Context::acquire(Path::new(root), edition, mode, false)?;
            let state = context.read()?;
            ensure(
                state.slots.last().is_some_and(|s| s.version == *version),
                "请从当前安装目录运行最新卸载程序。",
            )?;
            if let [desktop] = extra {
                context.refresh_desktop(Path::new(desktop), None)?;
            }
            context.remove(Path::new(dest))
        }
        _ => Err("invalid command".into()),
    }
}

fn main() -> ExitCode {
    match run(&env::args().skip(1).collect::<Vec<_>>()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(31)
        }
    }
}
