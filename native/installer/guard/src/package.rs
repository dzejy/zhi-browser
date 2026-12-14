use super::{Result, Slot, ensure};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashSet};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::MetadataExt;
use std::path::{Component, Path, PathBuf, Prefix};
use tempfile::NamedTempFile;

pub const MANIFEST: &str = "build-manifest.json";
const LIMIT: u64 = 16 * 1024 * 1024;

#[derive(Deserialize)]
pub struct Package {
    version: String,
    edition: String,
    arch: String,
    files: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    path: String,
    size: u64,
    sha256: String,
}

pub fn valid_hash(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|x| x.is_ascii_hexdigit() && !x.is_ascii_uppercase())
}

fn valid_name(s: &str) -> bool {
    if s.is_empty()
        || s.ends_with([' ', '.'])
        || s.chars().any(|c| {
            c.is_control()
                || r#"\/:*?"<>|"#.contains(c)
                || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
    {
        return false;
    }
    let base = s
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    if matches!(
        base.as_str(),
        "CON" | "NUL" | "AUX" | "PRN" | "CLOCK$" | "CONIN$" | "CONOUT$"
    ) {
        return false;
    }
    let port = base
        .strip_prefix("COM")
        .or_else(|| base.strip_prefix("LPT"));
    !port.is_some_and(|t| t.chars().count() == 1 && "0123456789¹²³".contains(t))
}

// A directory junction anywhere in the chain is sufficient to escape the target.
pub fn check_path(path: &Path) -> Result<()> {
    let mut parts = path.components();
    ensure(
        matches!(parts.next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
            && matches!(parts.next(), Some(Component::RootDir)),
        "a local absolute drive path is required",
    )?;
    for part in parts {
        ensure(
            matches!(part, Component::Normal(n) if n.to_str().is_some_and(valid_name)),
            "unsafe path segment",
        )?;
    }
    for p in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        match fs::symlink_metadata(p) {
            Ok(m) => ensure(m.file_attributes() & 0x400 == 0, "reparse point")?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => break,
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

pub fn present(path: &Path) -> Result<bool> {
    check_path(path)?;
    Ok(path.try_exists()?)
}

/// Pin each ancestor without FILE_SHARE_DELETE. A junction inserted between
/// inspection and open is rejected on the handle rather than followed.
pub fn hold_parents(dir: &Path, create: bool) -> Result<Vec<File>> {
    check_path(dir)?;
    let mut leases = Vec::new();
    for part in dir
        .ancestors()
        .filter(|p| p.parent().is_some())
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        if create && !part.try_exists()? {
            match fs::create_dir(part) {
                Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e.into()),
                _ => {}
            }
        }
        leases.push(zhi_winfiles::hold_directory(part)?);
    }
    Ok(leases)
}
fn pin(path: &Path) -> Result<Vec<File>> {
    check_path(path)?;
    hold_parents(path.parent().ok_or("missing file parent")?, false)
}

pub fn remove_owned(path: &Path, wanted: &str) -> Result<()> {
    let _parents = pin(path)?;
    let held = zhi_winfiles::hold_file(path, true)?;
    ensure(
        scan(held.try_clone()?, io::sink())? == wanted,
        "owned file changed",
    )?;
    zhi_winfiles::remove_opened(held)?;
    Ok(())
}

pub fn small(path: &Path) -> Result<Vec<u8>> {
    let _parents = pin(path)?;
    let f = zhi_winfiles::hold_file(path, false)?;
    let mut bytes = Vec::new();
    f.take(LIMIT + 1).read_to_end(&mut bytes)?;
    ensure(bytes.len() as u64 <= LIMIT, "metadata too large")?;
    Ok(bytes)
}

fn scan(mut source: File, mut output: impl Write) -> Result<String> {
    let mut sha = Sha256::new();
    let mut buffer = vec![0_u8; 256 * 1024];
    loop {
        let n = source.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        sha.update(&buffer[..n]);
        output.write_all(&buffer[..n])?;
    }
    Ok(format!("{:x}", sha.finalize()))
}

pub fn digest(path: &Path) -> Result<String> {
    let _parents = pin(path)?;
    scan(zhi_winfiles::hold_file(path, false)?, io::sink())
}

fn verify_destination(from: &Path, to: &Path, ledger: Option<[u8; 32]>) -> Result<()> {
    check_path(from)?;
    check_path(to)?;
    if let Some(expected) = ledger {
        ensure(
            to.file_name().is_some_and(|s| s == super::LEDGER)
                && Sha256::digest(small(to)?)[..] == expected,
            "installation ledger changed",
        )?;
    }
    Ok(())
}

/// A last reader can briefly keep a name pending deletion on Windows. Keep
/// both parent leases, recheck paths and any accepted ledger *each* time.
/// Payload, helper and shortcut publication are always create-only, even on
/// a retry. A competing occupant must survive an interrupted install.
pub(super) fn persist(
    mut tmp: NamedTempFile,
    to: &Path,
    ledger: Option<[u8; 32]>,
    retired: bool,
) -> Result<()> {
    use std::time::{Duration, Instant};
    let deadline = Instant::now() + Duration::from_millis(1800);
    let transient = |io: &io::Error| {
        Instant::now() < deadline && matches!(io.raw_os_error(), Some(5 | 32 | 33))
    };
    // MoveFileEx can report ERROR_ALREADY_EXISTS for a name we just
    // retired. An unrelated new regular file opens successfully, so only
    // retry a still locked (or meanwhile disappeared) directory entry.
    let pending = |io: &io::Error| {
        retired
            && ledger.is_none()
            && Instant::now() < deadline
            && io.kind() == io::ErrorKind::AlreadyExists
            && zhi_winfiles::hold_file(to, false)
                .is_err_and(|e| transient(&e) || e.kind() == io::ErrorKind::NotFound)
    };
    loop {
        if let Err(e) = verify_destination(tmp.path(), to, ledger) {
            if e.downcast_ref::<io::Error>().is_some_and(transient) {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
            return Err(e);
        }
        let result = if ledger.is_some() {
            tmp.persist(to)
        } else {
            tmp.persist_noclobber(to)
        };
        match result {
            Ok(_) => return Ok(()),
            Err(e) if transient(&e.error) || pending(&e.error) => {
                tmp = e.file;
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => return Err(e.into()),
        }
    }
}

// Temporary files stay outside executable search paths. The entire file is
// flushed and checked before publishing. Executables are never replaced.
pub fn publish(
    staging: &Path,
    from: &Path,
    to: &Path,
    wanted: &str,
    replace_known: Option<&str>,
) -> Result<()> {
    let _from = pin(from)?;
    let _stage = hold_parents(staging, false)?;
    let _to = pin(to)?;
    let mut file = NamedTempFile::new_in(staging)?;
    ensure(
        scan(zhi_winfiles::hold_file(from, false)?, &mut file)? == wanted,
        "source changed",
    )?;
    file.as_file().sync_all()?;
    if let Some(current) = replace_known {
        // Both replaceable targets have a durable pending digest. Deleting
        // only the verified open handle and publishing without replacement
        // protects any unrelated file that races the second name lookup.
        remove_owned(to, current)?;
    }
    persist(file, to, None, replace_known.is_some())
}

fn names(dir: &Path, root: &Path, known: &HashSet<String>, dirs: &BTreeSet<PathBuf>) -> Result<()> {
    check_path(dir)?;
    for item in fs::read_dir(dir)? {
        let path = item?.path();
        check_path(&path)?;
        let relative = path.strip_prefix(root)?;
        if path.is_dir() {
            ensure(dirs.contains(relative), "unlisted package directory")?;
            names(&path, root, known, dirs)?;
        } else {
            let name = relative
                .to_str()
                .ok_or("non-Unicode package path")?
                .replace('\\', "/");
            ensure(known.contains(&name), "unlisted package file")?;
        }
    }
    Ok(())
}

impl Package {
    pub fn read(root: &Path, edition: &str, slot: &Slot) -> Result<Self> {
        slot.validate()?;
        let m = root.join(MANIFEST);
        let bytes = small(&m)?;
        ensure(
            format!("{:x}", Sha256::digest(&bytes)) == slot.sha256,
            "manifest digest",
        )?;
        let mut p: Self =
            serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))?;
        ensure(
            p.arch == "x64" && p.version == slot.version && p.edition == edition,
            "wrong release or edition",
        )?;
        ensure(p.files.len() < 32_768, "too many package entries")?;
        let mut seen = HashSet::from([MANIFEST.to_uppercase()]);
        for item in &p.files {
            ensure(
                item.path.split('/').all(valid_name)
                    && item.path.encode_utf16().count() < 230
                    && seen.insert(item.path.to_uppercase())
                    && valid_hash(&item.sha256),
                "invalid manifest entry",
            )?;
        }
        for required in [
            "zhi5.exe",
            "zhi5.dll",
            "zhi_ui.dll",
            "zhi-bridge.exe",
            "mihomo.exe",
            "libcef.dll",
            "icudtl.dat",
            "resources.pak",
            "locales/zh-CN.pak",
        ] {
            ensure(
                p.files.iter().any(|e| e.path == required && e.size > 0),
                "required component missing",
            )?;
        }
        ensure(
            p.files
                .iter()
                .any(|e| e.path.starts_with("licenses/") && e.size > 0),
            "licenses missing",
        )?;
        // Removal consumes this order and installation uses its reverse. A
        // launchable browser is the final published file and the first revoked.
        p.files.sort_by_key(|e| match e.path.as_str() {
            "zhi5.exe" => 0,
            s if s.ends_with(".exe") => 1,
            _ => 2,
        });
        p.files.push(Entry {
            path: MANIFEST.to_owned(),
            size: bytes.len() as u64,
            sha256: slot.sha256.clone(),
        });
        Ok(p)
    }

    fn directories(&self) -> BTreeSet<PathBuf> {
        self.files
            .iter()
            .flat_map(|f| Path::new(&f.path).ancestors().skip(1))
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .collect()
    }

    pub fn fit(&self, root: &Path) -> Result<()> {
        for item in &self.files {
            let path = root.join(&item.path);
            ensure(
                path.as_os_str().encode_wide().count() < 245,
                "installation path too long",
            )?;
            check_path(&path)?;
        }
        Ok(())
    }

    pub fn check(&self, root: &Path, allow_extras: bool, allow_missing: bool) -> Result<()> {
        self.check_contents(root, allow_extras, allow_missing, false)
    }
    /// Check for open writers or files without delete sharing before changing
    /// the ledger or removing a single program file.
    pub fn verify_removal(&self, root: &Path, allow_missing: bool) -> Result<()> {
        self.check_contents(root, true, allow_missing, true)
    }
    fn check_contents(
        &self,
        root: &Path,
        allow_extras: bool,
        allow_missing: bool,
        remove: bool,
    ) -> Result<()> {
        if !allow_extras {
            let known = self.files.iter().map(|i| i.path.clone()).collect();
            names(root, root, &known, &self.directories())?;
        }
        for item in &self.files {
            let f = root.join(&item.path);
            if !present(&f)? && allow_missing {
                continue;
            }
            let _parents = pin(&f)?;
            let file = zhi_winfiles::hold_file(&f, remove)?;
            ensure(
                file.metadata()?.len() == item.size && scan(file, io::sink())? == item.sha256,
                "package file missing or changed",
            )?;
        }
        Ok(())
    }

    pub fn install(&self, src: &Path, dest: &Path, stage: &Path) -> Result<()> {
        let _slot = hold_parents(dest, true)?;
        self.check(dest, false, true)?;
        for dir in self.directories() {
            let d = dest.join(dir);
            hold_parents(&d, true)?;
        }
        for item in self.files.iter().rev() {
            let to = dest.join(&item.path);
            if !present(&to)? {
                publish(stage, &src.join(&item.path), &to, &item.sha256, None)?;
            }
        }
        self.check(dest, false, false)
    }

    // Never recursively remove a directory. An unlisted file or replacement
    // belonging to the user must survive, even during an interrupted uninstall.
    pub fn remove(&self, root: &Path) -> Result<()> {
        for item in &self.files {
            let path = root.join(&item.path);
            if present(&path)? {
                remove_owned(&path, &item.sha256)?;
            }
        }
        for relative in self.directories().iter().rev() {
            remove_empty(&root.join(relative))?;
        }
        remove_empty(root)
    }
}

pub fn remove_empty(path: &Path) -> Result<()> {
    if !present(path)? {
        return Ok(());
    }
    let _parents = pin(path)?;
    if present(path)? && fs::read_dir(path)?.next().is_none() {
        fs::remove_dir(path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_aliases_and_escape() {
        for s in [
            "",
            " ",
            ".",
            "..",
            "a\\..",
            "CON.txt",
            "x.",
            "COM¹",
            "a:b",
            "NUL",
            "a\u{202e}txt.exe",
        ] {
            assert!(!valid_name(s), "{s}");
        }
        for s in ["语言 包", "zh-CN.pak", "智浏览器.exe", "COM10"] {
            assert!(valid_name(s), "{s}");
        }
        assert!(check_path(Path::new(r"C:\temp\..\x")).is_err());
        assert!(check_path(Path::new(r"\\server\share\x")).is_err());
    }
}
