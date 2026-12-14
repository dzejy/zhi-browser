use super::{Entry, Error, Path, PathBuf, Result};
use sha2::{Digest, Sha256};
use std::{fs, io::Read};

pub(super) fn check_name(raw: &str) -> Result<()> {
    let stem = raw
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let reserved = matches!(
        stem.as_str(),
        "CON" | "AUX" | "PRN" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) || ["LPT", "COM"].iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|n| {
            matches!(
                n,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    });
    if reserved
        || raw.is_empty()
        || raw.encode_utf16().count() > 180
        || raw.starts_with('.')
        || raw.trim() != raw
        || raw.ends_with('.')
        || raw.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        || raw
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
    {
        return Err(Error::Invalid("文件名包含保留字符、设备名或长度超限"));
    }
    Ok(())
}

pub(super) fn plain(path: &Path) -> Result<fs::Metadata> {
    let md = path.symlink_metadata()?;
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
    Ok(md)
}
pub(super) fn directory(dir: &Path) -> Result<()> {
    crate::local_path::check(dir)?;
    if !plain(dir)?.is_dir() {
        return Err(Error::Invalid("下载目录无效"));
    }
    Ok(())
}
pub(super) fn reserve(dir: &Path, name: &str, occupied: impl Fn(&Path) -> bool) -> Result<PathBuf> {
    directory(dir)?;
    check_name(name)?;
    let mut stem = name;
    let mut extension = String::new();
    if let Some((prefix, ext)) = name.rsplit_once('.') {
        stem = prefix;
        extension = format!(".{ext}")
    }
    for index in 0..10000 {
        let value = if index == 0 {
            name.to_owned()
        } else {
            format!("{stem} ({index}){extension}")
        };
        check_name(&value)?;
        let candidate = dir.join(value);
        if !occupied(&candidate) && !candidate.try_exists()? {
            return Ok(candidate);
        }
    }
    Err(Error::Invalid("同名文件过多，请另选名称"))
}
pub(super) fn stage(root: &Path, e: &Entry, index: usize) -> PathBuf {
    root.join(format!("{}-{}-{index}.partial", e.job.id, e.generation))
}
pub(super) fn verify_file(path: &Path, expected: &str, size: u64) -> Result<()> {
    let file = crate::local_path::read_handle(path)?;
    verify_open(&file, expected, size)
}
pub(super) fn verify_open(file: &fs::File, expected: &str, size: u64) -> Result<()> {
    let md = file.metadata()?;
    // Bound reads even when an interrupted publication's target was replaced
    // by a much larger file or grows during verification.
    if md.len() != size {
        return Err(Error::Changed);
    }
    let mut f = file.take(size.saturating_add(1));
    let mut buffer = vec![0u8; 128 * 1024];
    let mut read = 0;
    let mut digest = Sha256::new();
    loop {
        let n = f.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        digest.update(&buffer[..n]);
        read += n as u64;
    }
    let after = f.get_ref().metadata()?;
    if read != size
        || after.len() != size
        || after.modified().ok() != md.modified().ok()
        || format!("{:x}", digest.finalize()) != expected
    {
        return Err(Error::Changed);
    }
    Ok(())
}
pub(super) fn discard_parts(root: &Path, entry: &Entry) {
    // Only deterministic part names inside the locked private directory.
    if directory(root).is_err() {
        return;
    }
    for part in &entry.job.parts {
        let path = stage(root, entry, part.index);
        if plain(&path).is_ok_and(|md| md.is_file()) {
            let _ = fs::remove_file(path);
        }
    }
}
