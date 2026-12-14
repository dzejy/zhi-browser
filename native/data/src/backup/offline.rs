//! Recovery to a new, explicitly selected offline directory. The current
//! profile never adopts a backup as its active state.
use super::{ArchivePreview, BackupInfo, BackupPassword, MAX_DB, metadata};
use crate::{Error, Result, Store, store::FILE};
use rusqlite::{Connection, MAIN_DB, Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum ArchiveRelation {
    Current,
    CleanupChanged,
    Independent,
}

pub(crate) fn relation(db: &Connection, preview: &ArchivePreview) -> Result<ArchiveRelation> {
    let (identity, epoch, pending): (String, u64, bool) = db.query_row(
        "SELECT identity,erase_epoch,pending_checkpoint FROM profile WHERE singleton=1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    Ok(if identity != preview.info.identity {
        ArchiveRelation::Independent
    } else if pending || epoch != preview.info.erase_epoch {
        ArchiveRelation::CleanupChanged
    } else {
        ArchiveRelation::Current
    })
}

impl Store {
    pub fn archive_relation(&self, preview: &ArchivePreview) -> Result<ArchiveRelation> {
        relation(&self.db, preview)
    }

    /// A foreign library can be recovered for offline review, never switched
    /// into the running profile. No active device credentials or session merge.
    pub fn recover_offline_archive(
        &self,
        path: impl AsRef<Path>,
        key: &BackupPassword,
        preview: &ArchivePreview,
        dest: impl AsRef<Path>,
        approved: bool,
    ) -> Result<BackupInfo> {
        let archive = Self::review_archive(path, key, preview, approved)?;
        let dest = dest.as_ref();
        let _lease = crate::local_path::pin_parent(dest)?;
        let parent = crate::local_path::output(dest)?;
        let _guard = Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;
        if self.archive_relation(preview)? != ArchiveRelation::Independent {
            return Err(Error::Denied);
        }
        let stage = tempfile::Builder::new()
            .prefix(".zhi-offline-")
            .tempdir_in(parent)?;
        let info = archive.backup(stage.path().join(FILE))?;
        let write = |name: &str, bytes: &[u8]| -> Result<()> {
            let path = stage.path().join(name);
            crate::local_path::output(&path)?;
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)?;
            file.write_all(bytes)?;
            file.sync_all()?;
            Ok(())
        };
        write("offline-manifest.json", &serde_json::to_vec_pretty(&info)?)?;
        write("离线副本说明.txt","这是原设备的明文资料库副本，可能包含会话、历史和截图。请保护目录访问权限，不要将此目录直接设为启动资料。需要在当前设备使用的内容，请从原加密备份中逐项选取。账号密钥、页面登录信息、外部文件和下载任务不会随此副本恢复。\r\n".as_bytes())?;
        let review = Self::review_offline_copy(stage.path())?;
        if review.archive_relation(preview)? != ArchiveRelation::Current {
            return Err(Error::Damaged);
        }
        drop(review);
        crate::local_path::output(dest)?;
        fs::rename(stage.path(), dest)?;
        let _ = stage.keep();
        Ok(info)
    }

    pub fn review_offline_copy(dir: impl AsRef<Path>) -> Result<Self> {
        let dir = dir.as_ref();
        let _lease = crate::local_path::pin_directory(dir)?;
        let mut bytes = Vec::new();
        crate::local_path::read_handle(&dir.join("offline-manifest.json"))?
            .take(2049)
            .read_to_end(&mut bytes)?;
        if bytes.len() > 2048 {
            return Err(Error::Damaged);
        }
        let info: BackupInfo = serde_json::from_slice(&bytes)?;
        if info.encrypted || info.bytes > MAX_DB {
            return Err(Error::Damaged);
        }
        let file = dir.join(FILE);
        for suffix in ["-wal", "-journal", "-shm"] {
            let sidecar = dir.join(format!("{FILE}{suffix}"));
            crate::local_path::check(&sidecar)?;
            if sidecar.try_exists()? && sidecar.metadata()?.len() != 0 {
                return Err(Error::Changed);
            }
        }
        // Bind validation to the exact bytes that are queried. Never let SQLite
        // create auxiliary files or follow a renamed file after validation.
        let mut image = zeroize::Zeroizing::new(Vec::new());
        crate::local_path::read_handle(&file)?
            .take(info.bytes + 1)
            .read_to_end(&mut image)?;
        if image.len() as u64 != info.bytes
            || image.len() < 100
            || !image.starts_with(b"SQLite format 3\0")
            || crate::model::hash(&*image) != info.sha256
        {
            return Err(Error::Damaged);
        }
        image[18] = 1;
        image[19] = 1;
        let mut memory = Connection::open_in_memory()?;
        memory.deserialize_read_exact(MAIN_DB, &image[..], image.len(), true)?;
        drop(image);
        memory.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA temp_store=MEMORY;")?;
        let db = Self::review_connection(memory)?;
        let (identity, epoch, revision, records) = metadata(&db.db)?;
        if identity != info.identity
            || epoch != info.erase_epoch
            || revision != info.state_revision
            || records != info.records
        {
            return Err(Error::Damaged);
        }
        Ok(db)
    }
}
