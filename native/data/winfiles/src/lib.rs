//! Narrow Windows boundary for keeping operations tied to an open handle.
//! Kept separate so that the data library retains forbid(unsafe_code).
#![cfg(windows)]
#![deny(unsafe_op_in_unsafe_fn)]

use std::{
    fs::File,
    io,
    mem::{offset_of, size_of},
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, Prefix},
};
use windows_sys::Win32::{
    Foundation::HANDLE,
    Storage::FileSystem::{
        DELETE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_INFO, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES,
        FILE_RENAME_INFO, FILE_SHARE_READ, FILE_SHARE_WRITE, FileDispositionInfo, FileRenameInfo,
        SetFileInformationByHandle,
    },
};

/// The caller checks the path from the volume downwards and retains each
/// parent until its child can no longer be accessed through that name.
pub fn hold_directory(path: &Path) -> io::Result<File> {
    let file = File::options()
        .access_mode(FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let md = file.metadata()?;
    if !md.is_dir() || md.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(file)
}

/// Hold an ordinary file for reading. Writers and replacement are refused.
/// A handle intended for a later rename or removal must have DELETE access
/// before any content verification. Requesting access does not mark deletion.
pub fn hold_file(path: &Path, allow_move: bool) -> io::Result<File> {
    let rights = FILE_GENERIC_READ | if allow_move { DELETE } else { 0 };
    let file = File::options()
        .access_mode(rights)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let md = file.metadata()?;
    if !md.is_file() || md.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(file)
}

/// Remove only the already verified file, never a name looked up twice.
/// The handle is consumed on success or error.
pub fn remove_opened(file: File) -> io::Result<()> {
    let md = file.metadata()?;
    if !md.is_file() || md.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: file is alive for the whole call. The Windows bindings define
    // the exact C representation and the input size, with no output buffer.
    let ok = unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            std::ptr::from_ref(&info).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    };
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

// FILE_RENAME_INFO ends with a variable length UTF-16 array. Giving the
// complete value a fixed capacity avoids pointer arithmetic and odd alignment.
#[repr(C)]
struct Rename {
    // Zero sets both ReplaceIfExists and all extended flags to false.
    flags_and_padding: usize,
    root: HANDLE,
    length: u32,
    name: [u16; 32768],
}
const _: () = {
    assert!(offset_of!(Rename, flags_and_padding) == offset_of!(FILE_RENAME_INFO, Anonymous));
    assert!(offset_of!(Rename, root) == offset_of!(FILE_RENAME_INFO, RootDirectory));
    assert!(offset_of!(Rename, length) == offset_of!(FILE_RENAME_INFO, FileNameLength));
    assert!(offset_of!(Rename, name) == offset_of!(FILE_RENAME_INFO, FileName));
};

/// Move the file referred to by this handle. The caller holds the checked
/// destination directories and opens the source for DELETE without sharing
/// write/delete. No path-based retry is safe when an operation fails.
pub fn rename_new(file: &File, destination: &Path) -> io::Result<()> {
    let mut parts = destination.components();
    if !matches!(parts.next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
        || parts.next() != Some(Component::RootDir)
        || destination.file_name().is_none()
        || !parts.all(|part| matches!(part, Component::Normal(_)))
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut info = Rename {
        flags_and_padding: 0,
        root: std::ptr::null_mut(),
        length: 0,
        name: [0; 32768],
    };
    for (index, unit) in destination.as_os_str().encode_wide().enumerate() {
        if unit == 0 || index >= info.name.len() - 1 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        info.name[index] = unit;
        info.length += 2;
    }
    let size = (offset_of!(Rename, name) + info.length as usize).max(size_of::<FILE_RENAME_INFO>());
    // SAFETY: The handle is borrowed for the duration of the synchronous
    // call. The fully initialized C-layout header and inline array have the
    // offsets asserted above. Size is at most the allocation size and the
    // file name length excludes the terminal zero. No output buffer is used.
    let ok = unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileRenameInfo,
            std::ptr::from_ref(&info).cast(),
            size as u32,
        )
    };
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
