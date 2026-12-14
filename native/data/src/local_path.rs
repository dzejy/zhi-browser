//! Local file boundaries shared by imports, exports and downloads. Validate the
//! path lexically first, then check ancestors from the root towards the leaf.
//! Never resolve a user path through an existing junction to inspect its target.
use crate::{Error, Result};
use std::{
    fs,
    io::ErrorKind,
    path::{Component, Path},
};

fn metadata_ok(md: &fs::Metadata) -> Result<()> {
    if md.file_type().is_symlink() {
        return Err(Error::Denied);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if md.file_attributes() & 0x400 != 0 {
            return Err(Error::Denied);
        }
    }
    Ok(())
}

/// Retain every checked ancestor for the duration of an operation that still
/// relies on names. Windows requires directory-list access for the no-delete
/// share to participate in rename checks. Attribute-only opens are insufficient.
#[derive(Default)]
pub(crate) struct DirectoryLease {
    #[cfg(windows)]
    _handles: Vec<fs::File>,
}

fn directories(dir: &Path, create: bool) -> Result<DirectoryLease> {
    check(dir)?;
    let mut lease = DirectoryLease::default();
    let ancestors = dir
        .ancestors()
        .filter(|p| p.parent().is_some())
        .collect::<Vec<_>>();
    for part in ancestors.into_iter().rev() {
        if create && !part.try_exists()? {
            match fs::create_dir(part) {
                Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(e.into()),
                _ => {}
            }
        }
        lease.hold(part)?;
    }
    Ok(lease)
}
impl DirectoryLease {
    fn hold(&mut self, part: &Path) -> Result<()> {
        #[cfg(windows)]
        let md = {
            let file = zhi_winfiles::hold_directory(part)?;
            let md = file.metadata()?;
            self._handles.push(file);
            md
        };
        #[cfg(not(windows))]
        let md = part.symlink_metadata()?;
        metadata_ok(&md)?;
        if !md.is_dir() {
            return Err(Error::Invalid("请选择本机目录"));
        }
        Ok(())
    }
}
pub(crate) fn pin_directory(dir: &Path) -> Result<DirectoryLease> {
    directories(dir, false)
}
pub(crate) fn create_directory(dir: &Path) -> Result<DirectoryLease> {
    directories(dir, true)
}
pub(crate) fn pin_parent(path: &Path) -> Result<DirectoryLease> {
    // Reject a reserved leaf before a missing ancestor can turn it into a
    // plain not-found error. Recheck the leaf after all parents are pinned.
    check(path)?;
    let lease = pin_directory(path.parent().ok_or(Error::Denied)?)?;
    check(path)?;
    Ok(lease)
}

#[cfg(windows)]
fn local_component(name: &std::ffi::OsStr) -> Result<()> {
    let s = name.to_str().ok_or(Error::Denied)?;
    let stem = s
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    if s.ends_with([' ', '.'])
        || s.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        || s.chars().any(|ch| {
            ch.is_control() || matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        || matches!(
            stem.as_str(),
            "CON" | "AUX" | "NUL" | "PRN" | "CONOUT$" | "CONIN$" | "CLOCK$"
        )
        || ["COM", "LPT"].iter().any(|p| {
            stem.strip_prefix(p).is_some_and(|v| {
                matches!(
                    v,
                    "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        })
    {
        return Err(Error::Denied);
    }
    Ok(())
}

/// Reject relative paths, traversal, remote shares, device names and
/// existing reparse points. A missing output leaf is allowed.
pub fn check(path: &Path) -> Result<()> {
    if !path.is_absolute() {
        return Err(Error::Invalid("请选择完整的本地路径"));
    }
    #[cfg(windows)]
    if !matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(
        p.kind(), std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)
    )) {
        return Err(Error::Denied);
    }
    for entry in path.components() {
        match entry {
            Component::ParentDir | Component::CurDir => return Err(Error::Denied),
            #[cfg(windows)]
            Component::Normal(s) => local_component(s)?,
            _ => (),
        }
    }
    let ancestors: Vec<_> = path.ancestors().collect();
    for part in ancestors.into_iter().rev() {
        match part.symlink_metadata() {
            Ok(md) => {
                metadata_ok(&md)?;
                if part != path && !md.is_dir() {
                    return Err(Error::Invalid("文件的上级必须是目录"));
                }
            }
            Err(e) if e.kind() == ErrorKind::NotFound => break,
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

/// Check the directory before creating any companion state. An offline
/// recovery tree must never grow a credential vault or download queue.
pub(crate) fn active_profile(dir: &Path) -> Result<()> {
    let marker = dir.join("offline-manifest.json");
    check(&marker)?;
    if marker.try_exists()? {
        return Err(Error::Invalid(
            "离线核对副本不能用作启动资料，请选择自己的资料目录",
        ));
    }
    Ok(())
}

/// A database path is a family of files. Check the journal paths before
/// SQLite can open or recover them, including before a first publication.
pub(crate) fn sqlite_family(path: &Path) -> Result<bool> {
    let mut main = false;
    for suffix in ["", "-wal", "-journal", "-shm"] {
        let mut name = path.as_os_str().to_os_string();
        name.push(suffix);
        let file = Path::new(&name);
        check(file)?;
        match file.symlink_metadata() {
            Ok(md) => {
                metadata_ok(&md)?;
                if !md.is_file() || (!suffix.is_empty() && !main) {
                    return Err(Error::Damaged);
                }
                main = true;
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(main)
}

/// Open an ordinary local file read-only. The caller sets the read budget
/// for its format and should use the returned handle rather than reopen it.
pub fn read_handle(path: &Path) -> Result<fs::File> {
    read_shared(path, false)
}

/// Open once and keep the same Windows file object for the final digest,
/// rename and possible rollback. The caller pins the source and target
/// directories until the new ledger state has committed.
#[cfg(windows)]
pub(crate) fn move_handle(path: &Path) -> Result<fs::File> {
    check(path)?;
    Ok(zhi_winfiles::hold_file(path, true)?)
}

pub(crate) fn read_shared(path: &Path, _hold: bool) -> Result<fs::File> {
    let _lease = pin_parent(path)?;
    if !path.symlink_metadata()?.is_file() {
        return Err(Error::Invalid("请选择普通文件"));
    }
    let mut options = fs::File::options();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Refuse a leaf replaced by a reparse point between check and open.
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
        if _hold {
            // FILE_SHARE_READ keeps a verified source from being changed
            // or removed while a Windows file transfer is prepared.
            options.share_mode(1);
        }
    }
    let file = options.open(path)?;
    let md = file.metadata()?;
    metadata_ok(&md)?;
    if !md.is_file() {
        return Err(Error::Denied);
    }
    Ok(file)
}

pub(crate) fn output(path: &Path) -> Result<&Path> {
    check(path)?;
    if path.file_name().is_none() || path.try_exists()? {
        return Err(Error::Invalid("请指定新的文件，已有文件会保留"));
    }
    path.parent().ok_or(Error::Invalid("输出位置"))
}

/// Publish a small local export on the destination volume without ever
/// replacing an existing path. Keep the result if the final read fails.
pub fn write_local_new(path: &Path, bytes: &[u8]) -> Result<()> {
    use sha2::{Digest, Sha256};
    use std::io::{Read, Write};
    let _lease = pin_parent(path)?;
    let parent = output(path)?;
    let mut staged = tempfile::Builder::new()
        .prefix(".zhi-export-")
        .tempfile_in(parent)?;
    staged.write_all(bytes)?;
    staged.as_file().sync_all()?;
    output(path)?;
    let saved = staged
        .persist_noclobber(path)
        .map_err(|e| Error::Io(e.error))?;
    drop(saved);
    let matches = || -> Result<bool> {
        let size = bytes.len() as u64;
        let mut actual = Sha256::new();
        let n = std::io::copy(
            &mut read_handle(path)?.take(size.saturating_add(1)),
            &mut actual,
        )?;
        Ok(n == size && actual.finalize() == Sha256::digest(bytes))
    };
    if !matches().unwrap_or(false) {
        return Err(Error::Invalid(
            "写入后复核失败，已保留输出文件，请检查后再试",
        ));
    }
    Ok(())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn leases_hold_all_ancestors_and_release_after_final_consumer() -> Result<()> {
        let root = tempfile::tempdir()?;
        let directory = root.path().join("父目录");
        let other = root.path().join("移动位置");
        let child = directory.join("子目录");
        let pin = create_directory(&child)?;
        let path = child.join("文件.txt");
        write_local_new(&path, b"sample")?;
        let second = pin_parent(&path)?;
        assert!(fs::rename(&directory, &other).is_err());
        assert!(fs::rename(&child, &other).is_err());
        drop(pin);
        assert!(fs::rename(&directory, &other).is_err());
        drop(second);
        fs::rename(&directory, &other)?;
        fs::rename(&other, &directory)?;
        let profile = crate::Store::open(&child)?;
        assert!(fs::rename(&directory, &other).is_err());
        drop(profile);
        fs::rename(&directory, &other)?;
        println!("held leaf and parent rejected renames, both released after dropping final guard");
        Ok(())
    }

    #[test]
    fn handle_move_cannot_replace_races_and_rollback_recovers_original() -> Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("甲.txt");
        let to = root.path().join("乙.txt");
        let old = root.path().join("已有.txt");
        fs::write(&path, b"file")?;
        fs::write(&old, b"preserve")?;
        let file = move_handle(&path)?;
        assert!(fs::rename(&path, &to).is_err());
        assert!(fs::OpenOptions::new().write(true).open(&path).is_err());
        assert!(zhi_winfiles::rename_new(&file, &old).is_err());
        zhi_winfiles::rename_new(&file, &to)?;
        assert!(!path.try_exists()?);
        assert!(fs::rename(&to, &path).is_err());
        fs::write(&path, b"late")?;
        assert!(zhi_winfiles::rename_new(&file, &path).is_err());
        assert_eq!(fs::read(&path)?, b"late");
        fs::rename(&path, root.path().join("其它.txt"))?;
        zhi_winfiles::rename_new(&file, &path)?;
        drop(file);
        assert_eq!(fs::read(&old)?, b"preserve");
        assert_eq!(fs::read(&path)?, b"file");
        assert!(!to.try_exists()?);
        Ok(())
    }
}
