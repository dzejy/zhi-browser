//! Local-only sealed envelopes. This is intentionally a different SQLite file
//! from both browser state and the transfer ledger. DPAPI encryption, account
//! binding and authenticated decryption remain in the credential provider.
use crate::{
    Error, Result,
    model::hash,
    store::{check_sqlite, open_file},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use rusqlite::{Connection, OptionalExtension, params};
use std::path::Path;
use tempfile::NamedTempFile;
use zeroize::Zeroizing;

const FILE: &str = "local-sealed.sqlite3";
const PREFIX: &str = "zhi5.dpapi.1.";

pub struct LocalSecrets {
    db: Connection,
    _lease: crate::local_path::DirectoryLease,
}
fn envelope(text: &str) -> Result<()> {
    if text.len() > 256 * 1024 {
        return Err(Error::Invalid("受保护凭据过长"));
    }
    let raw = text.strip_prefix(PREFIX).ok_or(Error::Denied)?;
    let decoded = Zeroizing::new(STANDARD.decode(raw).map_err(|_| Error::Denied)?);
    if decoded.len() < 64 {
        return Err(Error::Denied);
    }
    Ok(())
}
fn create(dir: &Path, path: &Path) -> Result<()> {
    let file = NamedTempFile::new_in(dir)?;
    {
        let mut db = open_file(file.path(), true)?;
        let tx = db.transaction()?;
        tx.execute_batch("PRAGMA application_id=0x5A48534C;PRAGMA user_version=1;
        CREATE TABLE host(id INTEGER PRIMARY KEY CHECK(id=1),nonce TEXT NOT NULL,checksum TEXT NOT NULL) STRICT;
        CREATE TABLE sealed(id TEXT PRIMARY KEY,value TEXT NOT NULL,checksum TEXT NOT NULL) STRICT,WITHOUT ROWID;")?;
        let mut entropy = [0u8; 16];
        getrandom::fill(&mut entropy).map_err(|_| Error::Denied)?;
        let id = entropy
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        tx.execute("INSERT INTO host VALUES(1,?,?)", params![id, hash(&id)])?;
        tx.commit()?;
    }
    file.as_file().sync_all()?;
    file.persist_noclobber(path)
        .map_err(|e| Error::Io(e.error))?;
    Ok(())
}

impl LocalSecrets {
    pub fn open(profile: impl AsRef<Path>) -> Result<Self> {
        let dir = profile.as_ref();
        crate::local_path::active_profile(dir)?;
        let lease = crate::local_path::create_directory(dir)?;
        crate::local_path::active_profile(dir)?;
        let path = dir.join(FILE);
        if !crate::local_path::sqlite_family(&path)? {
            create(dir, &path)?
        }
        let md = path.symlink_metadata()?;
        if md.file_type().is_symlink() || !md.is_file() || md.len() < 100 {
            return Err(Error::Damaged);
        }
        let db = open_file(&path, true)?;
        let version = db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?;
        if version > 1 {
            return Err(Error::Future);
        }
        if version != 1
            || db.query_row("PRAGMA application_id", [], |r| r.get::<_, u32>(0))? != 0x5A48534C
        {
            return Err(Error::Damaged);
        }
        check_sqlite(&db)?;
        db.execute_batch(
            "PRAGMA secure_delete=ON; PRAGMA synchronous=FULL; PRAGMA journal_mode=DELETE;",
        )?;
        let store = Self { db, _lease: lease };
        store.host_id()?;
        Ok(store)
    }
    pub fn host_id(&self) -> Result<String> {
        let (id, check): (String, String) =
            self.db
                .query_row("SELECT nonce,checksum FROM host WHERE id=1", [], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })?;
        if id.len() != 32 || !id.bytes().all(|v| v.is_ascii_hexdigit()) || hash(&id) != check {
            return Err(Error::Damaged);
        }
        Ok(id)
    }
    fn slot(&self, id: &str) -> Result<String> {
        if id.is_empty() || id.len() > 256 || id.chars().any(char::is_control) {
            return Err(Error::Invalid("账号引用"));
        }
        Ok(hash(format!("{}\0{id}", self.host_id()?)))
    }
    pub fn put(&self, account_id: &str, sealed: &str) -> Result<()> {
        let id = self.slot(account_id)?;
        envelope(sealed)?;
        let checksum = hash(format!("{id}\0{sealed}"));
        self.db.execute("INSERT INTO sealed VALUES(?,?,?) ON CONFLICT(id) DO UPDATE SET value=excluded.value,checksum=excluded.checksum",
            params![id,sealed,checksum])?;
        Ok(())
    }
    pub fn get(&self, account_id: &str) -> Result<Option<String>> {
        let id = self.slot(account_id)?;
        let Some((value, check)) = self
            .db
            .query_row("SELECT value,checksum FROM sealed WHERE id=?", [&id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .optional()?
        else {
            return Ok(None);
        };
        if hash(format!("{id}\0{value}")) != check {
            return Err(Error::Damaged);
        }
        envelope(&value)?;
        Ok(Some(value))
    }
    pub fn forget(&self, account_id: &str) -> Result<()> {
        self.db
            .execute("DELETE FROM sealed WHERE id=?", [self.slot(account_id)?])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Scope, Store};
    use std::fs;

    #[test]
    fn account_slots_are_local_only_and_damage_fails_closed() -> Result<()> {
        let profile = tempfile::tempdir()?;
        let other = tempfile::tempdir()?;
        let here = LocalSecrets::open(profile.path())?;
        let there = LocalSecrets::open(other.path())?;
        let host = here.host_id()?;
        assert_ne!(host, there.host_id()?);
        let sealed = format!("{PREFIX}{}", STANDARD.encode([5u8; 128]));
        let second = format!("{PREFIX}{}", STANDARD.encode([19u8; 128]));
        assert!(here.put("api-1", "plaintext").is_err());
        assert!(here.put("api-1", "zhi5.dpapi.1.1234").is_err());
        here.put("api-1", &sealed)?;
        here.put("chatgpt-1", &second)?;
        assert_eq!(there.get("api-1")?, None);
        drop(here);
        let here = LocalSecrets::open(profile.path())?;
        assert_eq!(here.host_id()?, host);
        assert_eq!(here.get("api-1")?, Some(sealed.clone()));
        let mut library = Store::open(profile.path())?;
        assert!(
            library
                .save_state(&serde_json::json!({"any":sealed}).to_string())
                .is_err()
        );
        let backup = profile.path().join("backup.bin");
        let records = profile.path().join("records.json");
        library.backup(&backup)?;
        library.export(Scope::default(), &records)?;
        for path in [backup, records] {
            let bytes = fs::read(path)?;
            assert!(!bytes.windows(PREFIX.len()).any(|v| v == PREFIX.as_bytes()));
        }
        here.forget("api-1")?;
        assert_eq!(here.get("api-1")?, None);
        assert_eq!(here.get("chatgpt-1")?, Some(second));
        here.db.execute("UPDATE sealed SET checksum='bad'", [])?;
        assert!(matches!(here.get("chatgpt-1"), Err(Error::Damaged)));
        here.db.execute("UPDATE host SET checksum='bad'", [])?;
        drop(here);
        assert!(matches!(
            LocalSecrets::open(profile.path()),
            Err(Error::Damaged)
        ));
        Ok(())
    }
}
