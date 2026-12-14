use crate::{CHANNEL, Error, Result};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::{
    collections::HashSet,
    fs,
    io::{Read, Write},
    path::{Component, Path},
};
use zeroize::Zeroizing;

const ORIGIN: &str = "local-signed-test";
const TARGET: &str = "windows-x86_64";
pub const MAX_METADATA: u64 = 16 * 1024 * 1024;

pub fn keypair() -> Result<SigningKey> {
    let mut secret = Zeroizing::new([0u8; 32]);
    getrandom::fill(secret.as_mut()).map_err(|_| Error::Signature)?;
    Ok(SigningKey::from_bytes(&secret))
}

pub(crate) fn hash(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub(crate) fn plain(path: &Path) -> Result<fs::Metadata> {
    let md = path.symlink_metadata()?;
    if md.file_type().is_symlink() {
        return Err(Error::UnsafePath);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if md.file_attributes() & 0x400 != 0 {
            return Err(Error::UnsafePath);
        }
    }
    Ok(md)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Digest {
    pub name: String,
    pub size: u64,
    pub sha256: String,
}
fn legal(name: &str) -> bool {
    if name.is_empty()
        || name.contains(['\\', ':', '\0', '*', '?', '"', '<', '>', '|'])
        || name
            .split('/')
            .any(|part| part.is_empty() || part.ends_with([' ', '.']))
        || name.chars().any(char::is_control)
    {
        return false;
    }
    Path::new(name)
        .components()
        .all(|p| matches!(p, Component::Normal(_)))
}

fn scan(root: &Path, folder: &Path, out: &mut Vec<Digest>) -> Result<()> {
    if !plain(folder)?.is_dir()
        || folder
            .components()
            .count()
            .saturating_sub(root.components().count())
            > 32
    {
        return Err(Error::UnsafePath);
    }
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        let md = plain(&path)?;
        if md.is_dir() {
            scan(root, &path, out)?;
            continue;
        }
        if !md.is_file() || out.len() >= 30000 {
            return Err(Error::UnsafePath);
        }
        let name = path
            .strip_prefix(root)
            .map_err(|_| Error::UnsafePath)?
            .to_str()
            .ok_or(Error::UnsafePath)?
            .replace('\\', "/");
        if !legal(&name) {
            return Err(Error::UnsafePath);
        }
        let mut sha = Sha256::new();
        let size = std::io::copy(&mut fs::File::open(path)?, &mut sha)?;
        if size != md.len() {
            return Err(Error::Changed);
        }
        out.push(Digest {
            name,
            size,
            sha256: format!("{:x}", sha.finalize()),
        });
    }
    Ok(())
}

pub fn inventory(dir: &Path) -> Result<Vec<Digest>> {
    let mut items = Vec::new();
    scan(dir, dir, &mut items)?;
    items.sort_by(|a, b| a.name.cmp(&b.name));
    let mut names = HashSet::new();
    if items.iter().any(|f| !names.insert(f.name.to_lowercase())) {
        return Err(Error::UnsafePath);
    }
    Ok(items)
}

pub(crate) fn duplicate(src: &Path, dst: &Path, files: &[Digest]) -> Result<()> {
    fs::create_dir(dst)?;
    for entry in files {
        if !legal(&entry.name) {
            return Err(Error::UnsafePath);
        }
        let from = src.join(&entry.name);
        if !plain(&from)?.is_file() {
            return Err(Error::Integrity);
        }
        let path = dst.join(&entry.name);
        fs::create_dir_all(path.parent().ok_or(Error::UnsafePath)?)?;
        let mut input = fs::File::open(from)?.take(entry.size.saturating_add(1));
        let mut file = fs::File::create_new(path)?;
        if std::io::copy(&mut input, &mut file)? != entry.size {
            return Err(Error::Changed);
        }
        file.flush()?;
        file.sync_all()?;
    }
    if inventory(dst)? != files {
        return Err(Error::Integrity);
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Release {
    pub sequence: u64,
    pub version: String,
    pub program: String,
    pub engine: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema: u8,
    pub channel: String,
    pub origin: String,
    pub target: String,
    pub issued: u64,
    pub expires: u64,
    pub release: Release,
    pub files: Vec<Digest>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Offer {
    pub message: String,
    pub signature: Vec<u8>,
}
impl Offer {
    pub fn prepare(
        key: &SigningKey,
        files: &Path,
        release: Release,
        issued: u64,
        ttl: u64,
    ) -> Result<Self> {
        Self::sign(
            key,
            &Manifest {
                schema: 1,
                channel: CHANNEL.into(),
                origin: ORIGIN.into(),
                target: TARGET.into(),
                issued,
                expires: issued.checked_add(ttl).ok_or(Error::Expired)?,
                release,
                files: inventory(files)?,
            },
        )
    }
    pub fn sign(key: &SigningKey, manifest: &Manifest) -> Result<Self> {
        let message = serde_json::to_string(manifest)?;
        if message.len() as u64 > MAX_METADATA {
            return Err(Error::Integrity);
        }
        let signature = key.sign(message.as_bytes()).to_bytes().to_vec();
        Ok(Self { message, signature })
    }
    pub fn verify(
        &self,
        trusted: &VerifyingKey,
        now: u64,
        floor: u64,
        root: &Path,
    ) -> Result<Manifest> {
        if self.message.len() as u64 > MAX_METADATA {
            return Err(Error::Integrity);
        }
        let signature = Signature::from_slice(&self.signature).map_err(|_| Error::Signature)?;
        trusted
            .verify_strict(self.message.as_bytes(), &signature)
            .map_err(|_| Error::Signature)?;
        let manifest: Manifest = serde_json::from_str(&self.message)?;
        let r = &manifest.release;
        if manifest.schema != 1
            || manifest.channel != CHANNEL
            || manifest.origin != ORIGIN
            || manifest.target != TARGET
            || !r.version.starts_with("5.0.")
            || r.version.len() > 80
            || r.program == r.engine
            || !r.program.to_ascii_lowercase().ends_with(".exe")
            || !legal(&r.program)
            || !legal(&r.engine)
        {
            return Err(Error::Target);
        }
        if manifest.issued > now
            || manifest.expires <= now
            || manifest.expires.saturating_sub(manifest.issued) > 31 * 86400
        {
            return Err(Error::Expired);
        }
        if r.sequence <= floor {
            return Err(Error::Downgrade);
        }
        for name in [&r.program, &r.engine] {
            if !manifest.files.iter().any(|e| e.name == *name && e.size > 0) {
                return Err(Error::Integrity);
            }
        }
        if inventory(root)? != manifest.files {
            return Err(Error::Integrity);
        }
        Ok(manifest)
    }
}
