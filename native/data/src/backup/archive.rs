//! A single portable encrypted file. The metadata is encrypted too. A preview
//! is bound to an exact ciphertext and never silently switches profiles.
use super::{BackupInfo, HEADER, MAX_DB, derive, hash, metadata, now_ms, persist, snapshot};
use crate::{Error, Result, Scope, Store, store::FILE};
use chacha20poly1305::{XNonce, aead::AeadInPlace};
use rusqlite::{Connection, MAIN_DB, Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
};
use tempfile::NamedTempFile;
use zeroize::Zeroizing;

const FORMAT: &[u8; 8] = b"ZHIARC02";
const LIMIT: u64 = MAX_DB + 4096;

pub struct BackupPassword(Zeroizing<String>);
impl BackupPassword {
    pub fn take(password: String) -> Self {
        Self(Zeroizing::new(password))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ArchivePreview {
    pub info: BackupInfo,
    pub fingerprint: String,
    pub scopes: Vec<(Scope, usize)>,
    /// Ownership and byte counts only, never pixels, titles or URLs.
    #[serde(default)]
    pub screenshots: Vec<(Scope, usize, u64)>,
}

fn read(path: &Path, key: &BackupPassword) -> Result<(ArchivePreview, Store)> {
    let mut file = crate::local_path::read_handle(path)?.take(LIMIT + 1);
    let mut buf = Zeroizing::new(Vec::new());
    file.read_to_end(&mut buf)?;
    if buf.len() as u64 > LIMIT || buf.len() <= HEADER + 20 || !buf.starts_with(FORMAT) {
        return Err(Error::Damaged);
    }
    let fingerprint = hash(&*buf);
    let header: [u8; HEADER] = buf[..HEADER].try_into().map_err(|_| Error::Damaged)?;
    let cipher = derive(key.0.as_bytes(), &header[8..24])?;
    buf.drain(..HEADER);
    cipher
        .decrypt_in_place(XNonce::from_slice(&header[24..]), &header, &mut *buf)
        .map_err(|_| Error::Invalid("备份口令不匹配或文件已损坏"))?;
    let n = u32::from_le_bytes(buf[..4].try_into().map_err(|_| Error::Damaged)?) as usize;
    if n > 2048 || n + 104 > buf.len() {
        return Err(Error::Damaged);
    }
    let info: BackupInfo = serde_json::from_slice(&buf[4..4 + n])?;
    let body = &mut buf[4 + n..];
    if !info.encrypted
        || info.bytes != body.len() as u64
        || info.sha256 != hash(&*body)
        || !body.starts_with(b"SQLite format 3\0")
    {
        return Err(Error::Damaged);
    }
    // Only the private in-memory representation uses rollback journal format.
    // The snapshot already contains all committed WAL frames.
    body[18] = 1;
    body[19] = 1;
    let mut db = Connection::open_in_memory()?;
    db.deserialize_read_exact(MAIN_DB, &body[..], body.len(), true)?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON; PRAGMA temp_store=MEMORY;")?;
    let (id, epoch, revision, count) = metadata(&db)?;
    if info.identity != id
        || info.erase_epoch != epoch
        || info.state_revision != revision
        || info.records != count
    {
        return Err(Error::Damaged);
    }
    let scopes=db.prepare("SELECT workspace,environment,count(*) FROM records WHERE purging=0 GROUP BY workspace,environment ORDER BY workspace,environment")?
        .query_map([],|r|Ok((Scope{workspace:r.get(0)?,environment:r.get(1)?},r.get(2)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let screenshots = crate::screenshot::summary(&db)?;
    Ok((
        ArchivePreview {
            info,
            fingerprint,
            scopes,
            screenshots,
        },
        Store::review_connection(db)?,
    ))
}

impl Store {
    pub fn save_archive(&self, dest: impl AsRef<Path>, key: &BackupPassword) -> Result<BackupInfo> {
        if key.0.chars().count() < 8 {
            return Err(Error::Invalid("请使用至少 8 个字符的备份口令"));
        }
        let dest = dest.as_ref();
        let _lease = crate::local_path::pin_parent(dest)?;
        crate::local_path::output(dest)?;
        let mut db = snapshot(&self.db)?;
        let (identity, erase_epoch, state_revision, records) = metadata(&db)?;
        let image = db.serialize(MAIN_DB)?;
        if image.len() as u64 > MAX_DB {
            return Err(Error::Invalid("快照超过 128 MiB"));
        }
        let info = BackupInfo {
            identity,
            erase_epoch,
            state_revision,
            records,
            created_ms: now_ms(),
            bytes: image.len() as u64,
            encrypted: true,
            sha256: hash(&*image),
        };
        let mut header = [0u8; HEADER];
        header[..8].copy_from_slice(FORMAT);
        getrandom::fill(&mut header[8..]).map_err(|_| Error::Denied)?;
        let info_bytes = serde_json::to_vec(&info)?;
        let mut plain = Zeroizing::new(Vec::with_capacity(image.len() + info_bytes.len() + 20));
        plain.extend_from_slice(&(info_bytes.len() as u32).to_le_bytes());
        plain.extend_from_slice(&info_bytes);
        plain.extend_from_slice(&image);
        derive(key.0.as_bytes(), &header[8..24])?
            .encrypt_in_place(XNonce::from_slice(&header[24..]), &header, &mut *plain)
            .map_err(|_| Error::Damaged)?;
        let mut out = NamedTempFile::new_in(crate::local_path::output(dest)?)?;
        out.write_all(&header)?;
        out.write_all(&plain)?;
        persist(out, dest)?;
        Ok(info)
    }

    pub fn inspect_archive(path: impl AsRef<Path>, key: &BackupPassword) -> Result<ArchivePreview> {
        Ok(read(path.as_ref(), key)?.0)
    }
    /// Explicit extraction always returns a query-only in-memory snapshot.
    pub fn review_archive(
        path: impl AsRef<Path>,
        key: &BackupPassword,
        preview: &ArchivePreview,
        approved: bool,
    ) -> Result<Self> {
        if !approved {
            return Err(Error::Denied);
        }
        let (current, store) = read(path.as_ref(), key)?;
        if current != *preview {
            return Err(Error::Changed);
        }
        Ok(store)
    }
    /// An explicit, second-authorized export, separate from ordinary text
    /// exports. Reopen and authenticate the supplied archive before publishing.
    pub fn extract_archive_images(
        path: impl AsRef<Path>,
        key: &BackupPassword,
        preview: &ArchivePreview,
        scope: Scope,
        dest: impl AsRef<Path>,
        approved: bool,
    ) -> Result<usize> {
        let archive = Self::review_archive(path, key, preview, approved)?;
        let (_, count, bytes) = preview
            .screenshots
            .iter()
            .copied()
            .find(|(s, _, _)| *s == scope)
            .ok_or(Error::Denied)?;
        crate::screenshot::extract(&archive.db, scope, count, bytes, dest.as_ref())
    }

    pub fn restore_archive(
        &self,
        path: impl AsRef<Path>,
        key: &BackupPassword,
        preview: &ArchivePreview,
        dest: impl AsRef<Path>,
    ) -> Result<()> {
        let archive = Self::review_archive(path, key, preview, true)?;
        let dest = dest.as_ref();
        crate::local_path::check(dest)?;
        let _guard = Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;
        let (id, epoch, _, _) = metadata(&self.db)?;
        if id != preview.info.identity || epoch != preview.info.erase_epoch {
            return Err(Error::Invalid("资料身份或清理记录不同，仅允许只读核对"));
        }
        let _lease = crate::local_path::create_directory(dest)?;
        if fs::read_dir(dest)?.next().is_some() {
            return Err(Error::Invalid("请选择新的空目录"));
        }
        archive.backup(dest.join(FILE))?;
        Ok(())
    }
}
