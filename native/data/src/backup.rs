use crate::model::{hash, now_ms};
use crate::store::{FILE, check_sqlite, open_file, validate_library};
use crate::{Error, Result, Store};
use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::{
    XChaCha20Poly1305, XNonce,
    aead::{AeadInPlace, KeyInit},
};
use rusqlite::{
    Connection, MAIN_DB,
    backup::{Backup, StepResult},
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
    time::{Duration, Instant},
};
use tempfile::NamedTempFile;
use zeroize::Zeroizing;
mod archive;
mod offline;
pub use archive::{ArchivePreview, BackupPassword};
pub use offline::ArchiveRelation;
pub(crate) use offline::relation;

pub(crate) const MAX_DB: u64 = 128 * 1024 * 1024;
const MAGIC: &[u8; 8] = b"ZHIBKP01";
const HEADER: usize = 8 + 16 + 24;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupInfo {
    pub identity: String,
    pub erase_epoch: u64,
    pub state_revision: u64,
    pub created_ms: i64,
    pub records: usize,
    pub bytes: u64,
    pub encrypted: bool,
    pub sha256: String,
}

pub(crate) fn snapshot(src: &Connection) -> Result<Connection> {
    let (pages, size): (u64, u64) = src.query_row(
        "SELECT page_count,page_size FROM pragma_page_count,pragma_page_size",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if pages.saturating_mul(size) > MAX_DB {
        return Err(Error::Invalid("快照超过 128 MiB"));
    }
    let mut dst = Connection::open_in_memory()?;
    dst.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA temp_store=MEMORY;")?;
    {
        let start = Instant::now();
        let copy = Backup::new(src, &mut dst)?;
        loop {
            match copy.step(256)? {
                StepResult::Done => break,
                StepResult::Busy | StepResult::Locked => return Err(Error::Busy),
                StepResult::More if start.elapsed() < Duration::from_secs(20) => {
                    if (copy.progress().pagecount as u64).saturating_mul(size) > MAX_DB {
                        return Err(Error::Invalid("快照增长过快"));
                    }
                }
                _ => return Err(Error::Busy),
            }
        }
    }
    check_sqlite(&dst)?;
    Ok(dst)
}

fn derive(password: &[u8], salt: &[u8]) -> Result<XChaCha20Poly1305> {
    if password.is_empty() || password.len() > 1024 {
        return Err(Error::Invalid("备份口令"));
    }
    let p = Params::new(64 * 1024, 3, 1, Some(32)).map_err(|_| Error::Invalid("口令参数"))?;
    let mut key = Zeroizing::new([0u8; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, p)
        .hash_password_into(password, salt, &mut *key)
        .map_err(|_| Error::Denied)?;
    Ok(XChaCha20Poly1305::new((&*key).into()))
}

fn metadata(db: &Connection) -> Result<(String, u64, u64, usize)> {
    let rev = validate_library(db)?;
    let (identity, epoch, records, pending): (String, u64, usize, bool) = db.query_row(
        "SELECT identity,erase_epoch,(SELECT count(*) FROM records),pending_checkpoint
         FROM profile WHERE singleton=1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    if pending {
        return Err(Error::Busy);
    }
    crate::screenshot::verify_all(db)?;
    Ok((identity, epoch, rev, records))
}

fn persist(file: NamedTempFile, dest: &Path) -> Result<()> {
    file.as_file().sync_all()?;
    crate::local_path::output(dest)?;
    file.persist_noclobber(dest)
        .map_err(|e| Error::Io(e.error))?;
    Ok(())
}

fn payload(src: &Path, info: &BackupInfo, pass: Option<&[u8]>) -> Result<Zeroizing<Vec<u8>>> {
    let mut bytes = Zeroizing::new(Vec::new());
    let mut input = crate::local_path::read_handle(src)?.take(MAX_DB + HEADER as u64 + 17);
    input.read_to_end(&mut bytes)?;
    if bytes.len() < 100
        || bytes.len() as u64 != info.bytes
        || bytes.len() as u64 > MAX_DB + HEADER as u64 + 16
        || hash(&*bytes) != info.sha256
    {
        return Err(Error::Damaged);
    }
    if info.encrypted {
        if &bytes[..8] != MAGIC {
            return Err(Error::Damaged);
        }
        let header: [u8; HEADER] = bytes[..HEADER].try_into().map_err(|_| Error::Damaged)?;
        let cipher = derive(pass.ok_or(Error::Denied)?, &header[8..24])?;
        bytes.drain(..HEADER);
        cipher
            .decrypt_in_place(XNonce::from_slice(&header[24..]), &header, &mut *bytes)
            .map_err(|_| Error::Denied)?;
    }
    if !bytes.starts_with(b"SQLite format 3\0") {
        return Err(Error::Damaged);
    }
    Ok(bytes)
}

impl Store {
    /// Stable witness for an update rehearsal. Includes the last committed WAL
    /// frames and the deletion epoch, without publishing another plaintext file.
    pub fn verification(&self) -> Result<BackupInfo> {
        let mut db = snapshot(&self.db)?;
        let (identity, erase_epoch, state_revision, records) = metadata(&db)?;
        let data = db.serialize(MAIN_DB)?;
        Ok(BackupInfo {
            identity,
            erase_epoch,
            state_revision,
            records,
            created_ms: now_ms(),
            bytes: data.len() as u64,
            encrypted: false,
            sha256: hash(&*data),
        })
    }

    /// A local backup is an entire *profile* snapshot, never a per-site or agent export.
    pub fn backup(&self, dest: impl AsRef<Path>) -> Result<BackupInfo> {
        self.save_backup(dest.as_ref(), None)
    }

    pub fn encrypted_backup(
        &self,
        dest: impl AsRef<Path>,
        passphrase: &[u8],
    ) -> Result<BackupInfo> {
        self.save_backup(dest.as_ref(), Some(passphrase))
    }

    fn save_backup(&self, dest: &Path, pass: Option<&[u8]>) -> Result<BackupInfo> {
        let _lease = crate::local_path::pin_parent(dest)?;
        let parent = crate::local_path::output(dest)?;
        let mut db = snapshot(&self.db)?;
        let (identity, epoch, rev, records) = metadata(&db)?;
        let data = db.serialize(MAIN_DB)?;
        if data.len() as u64 > MAX_DB {
            return Err(Error::Invalid("快照超过 128 MiB"));
        }
        let mut file = NamedTempFile::new_in(parent)?;
        let mut buf = Zeroizing::new(data.to_vec());
        if let Some(key) = pass {
            let mut header = [0u8; HEADER];
            header[..8].copy_from_slice(MAGIC);
            getrandom::fill(&mut header[8..]).map_err(|_| Error::Denied)?;
            let cipher = derive(key, &header[8..24])?;
            cipher
                .encrypt_in_place(XNonce::from_slice(&header[24..]), &header, &mut *buf)
                .map_err(|_| Error::Denied)?;
            buf.splice(..0, header);
        }
        file.write_all(&buf)?;
        let info = BackupInfo {
            identity,
            erase_epoch: epoch,
            state_revision: rev,
            records,
            created_ms: now_ms(),
            bytes: buf.len() as u64,
            encrypted: pass.is_some(),
            sha256: hash(&*buf),
        };
        persist(file, dest)?;
        Ok(info)
    }

    /// A backup never overwrites a live library or imports into the current profile.
    /// A newer erase epoch vetoes a stale snapshot, even if its checksum is valid.
    pub fn restore_copy(
        &self,
        src: impl AsRef<Path>,
        info: &BackupInfo,
        passphrase: Option<&[u8]>,
        new_dir: impl AsRef<Path>,
    ) -> Result<()> {
        let (profile, epoch, _, _) = metadata(&self.db)?;
        if profile != info.identity || epoch != info.erase_epoch {
            return Err(Error::Conflict);
        }
        let data = payload(src.as_ref(), info, passphrase)?;
        let dir = new_dir.as_ref();
        let _lease = crate::local_path::create_directory(dir)?;
        if fs::read_dir(dir)?.next().is_some() {
            return Err(Error::Conflict);
        }
        let mut temp = NamedTempFile::new_in(dir)?;
        temp.write_all(&data)?;
        temp.flush()?;
        {
            let db = open_file(temp.path(), false)?;
            let (id, e, rev, count) = metadata(&db)?;
            if id != profile || e != epoch || rev != info.state_revision || count != info.records {
                return Err(Error::Damaged);
            }
        }
        let _guard = rusqlite::Transaction::new_unchecked(
            &self.db,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        let (id, e, _, _) = metadata(&self.db)?;
        if id != profile || e != epoch {
            return Err(Error::Conflict);
        }
        persist(temp, &dir.join(FILE))?;
        Ok(())
    }
}
