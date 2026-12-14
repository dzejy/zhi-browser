//! A/B rehearsal. Each random slot has immutable signed binaries and its own
//! writable database. A pending slot never becomes active merely by existing.
use crate::{
    Digest, Error, Offer, Release, Result, keypair,
    signed::{MAX_METADATA, duplicate, hash, inventory, plain},
};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;
use zhi_data::{BackupInfo, Store};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Witness {
    identity: String,
    erase_epoch: u64,
    state_revision: u64,
    sha256: String,
    assets: String,
}
impl Witness {
    fn from(info: &BackupInfo, assets: &[Digest]) -> Result<Self> {
        Ok(Self {
            identity: info.identity.clone(),
            erase_epoch: info.erase_epoch,
            state_revision: info.state_revision,
            sha256: info.sha256.clone(),
            assets: hash(serde_json::to_vec(assets)?),
        })
    }
    fn read(profile: &Path) -> Result<Self> {
        if !plain(profile)?.is_dir() {
            return Err(Error::UnsafePath);
        }
        let info = Store::read_only(profile)?.verification()?;
        Self::from(&info, &attachments(profile)?)
    }
}
fn attachments(profile: &Path) -> Result<Vec<Digest>> {
    let files = profile.join("attachments");
    if !files.try_exists()? {
        return Ok(Vec::new());
    }
    inventory(&files)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Slot {
    id: String,
    release: Release,
    signed_manifest: String,
    data: Witness,
}
impl Slot {
    fn home(&self, root: &Path) -> Result<PathBuf> {
        if self.id.len() != 32 || !self.id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Error::UnsafePath);
        }
        let home = root.join("slots").join(&self.id);
        if !plain(&home)?.is_dir() {
            return Err(Error::UnsafePath);
        }
        Ok(home)
    }
    fn profile(&self, root: &Path) -> Result<PathBuf> {
        Ok(self.home(root)?.join("profile/Default"))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Staged {
    slot: Slot,
    original: Witness,
}
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
struct Journal {
    highest: u64,
    active: Option<Slot>,
    previous: Option<Slot>,
    pending: Option<Staged>,
    failed: Vec<Slot>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Authenticated {
    value: String,
    signature: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    pub app: PathBuf,
    pub exe: PathBuf,
    pub profile: PathBuf,
    pub release: Release,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    Trusted(Launch),
    RolledBack(Launch),
    Offline,
}

pub struct Manager {
    root: PathBuf,
    package_key: VerifyingKey,
    // A second short-lived key authenticates local decisions. Never embedded in
    // a package, a profile, a receipt, a release binary or the supplied source.
    journal_key: SigningKey,
}

fn limited(path: &Path) -> Result<Vec<u8>> {
    let md = plain(path)?;
    if !md.is_file() || md.len() > MAX_METADATA * 2 {
        return Err(Error::Integrity);
    }
    let mut data = Vec::new();
    fs::File::open(path)?
        .take(MAX_METADATA * 2 + 1)
        .read_to_end(&mut data)?;
    if data.len() as u64 != md.len() {
        return Err(Error::Changed);
    }
    Ok(data)
}
impl Manager {
    /// Root is created by this call and may not refer to an existing install.
    pub fn create(root: &Path, package_key: VerifyingKey) -> Result<Self> {
        fs::create_dir(root)?;
        fs::create_dir(root.join("slots"))?;
        let manager = Self {
            root: root.to_path_buf(),
            package_key,
            journal_key: keypair()?,
        };
        fs::write(root.join("package-public.key"), package_key.as_bytes())?;
        fs::write(
            root.join("journal-public.key"),
            manager.journal_key.verifying_key().as_bytes(),
        )?;
        manager.commit(&Journal::default())?;
        Ok(manager)
    }
    fn commit(&self, state: &Journal) -> Result<()> {
        let value = serde_json::to_string(state)?;
        let signature = self.journal_key.sign(value.as_bytes()).to_bytes().to_vec();
        let mut temp = NamedTempFile::new_in(&self.root)?;
        serde_json::to_writer(&mut temp, &Authenticated { value, signature })?;
        temp.flush()?;
        temp.as_file().sync_all()?;
        temp.persist(self.root.join("cohorts.json"))
            .map_err(|e| e.error)?;
        Ok(())
    }
    fn read(&self) -> Result<Journal> {
        let record: Authenticated =
            serde_json::from_slice(&limited(&self.root.join("cohorts.json"))?)?;
        let sig = Signature::from_slice(&record.signature).map_err(|_| Error::Signature)?;
        self.journal_key
            .verifying_key()
            .verify_strict(record.value.as_bytes(), &sig)
            .map_err(|_| Error::Signature)?;
        Ok(serde_json::from_str(&record.value)?)
    }
    fn initial(&self, current: &Journal) -> Result<PathBuf> {
        match &current.active {
            Some(slot) => slot.profile(&self.root),
            None => Ok(self.seed()),
        }
    }
    pub fn seed(&self) -> PathBuf {
        self.root.join("seed/Default")
    }
    pub fn high_watermark(&self) -> Result<u64> {
        Ok(self.read()?.highest)
    }
    pub fn has_pending(&self) -> Result<bool> {
        Ok(self.read()?.pending.is_some())
    }
    pub fn failed_profiles(&self) -> Result<Vec<PathBuf>> {
        self.read()?
            .failed
            .iter()
            .map(|slot| slot.profile(&self.root))
            .collect()
    }
    pub fn prepare(
        &self,
        input: &Path,
        offer: &Offer,
        now: u64,
        quota: Option<u64>,
    ) -> Result<Launch> {
        let mut state = self.read()?;
        if state.pending.is_some() {
            return Err(Error::Busy);
        }
        let manifest = offer.verify(&self.package_key, now, state.highest, input)?;
        let source = self.initial(&state)?;
        let db = Store::read_only(&source)?;
        let info = db.verification()?;
        let assets = attachments(&source)?;
        let original = Witness::from(&info, &assets)?;
        let required = manifest
            .files
            .iter()
            .chain(assets.iter())
            .try_fold(info.bytes, |a, f| a.checked_add(f.size))
            .ok_or(Error::Space)?;
        let available = fs2::available_space(&self.root)?.min(quota.unwrap_or(u64::MAX));
        if available < required.saturating_add(1024 * 1024) {
            return Err(Error::Space);
        }
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).map_err(|_| Error::Signature)?;
        let id = hash(random)[..32].to_owned();
        let home = self.root.join("slots").join(&id);
        fs::create_dir(&home)?;
        let app = home.join("app");
        let profile = home.join("profile/Default");
        duplicate(input, &app, &manifest.files)?;
        fs::create_dir_all(&profile)?;
        let backup = db.backup(profile.join("library.sqlite3"))?;
        if original != Witness::from(&backup, &assets)? {
            return Err(Error::Changed);
        }
        if !assets.is_empty() {
            duplicate(
                &source.join("attachments"),
                &profile.join("attachments"),
                &assets,
            )?;
        }
        let signed = serde_json::to_vec(offer)?;
        fs::write(home.join("package.json"), &signed)?;
        let data = Witness::read(&profile)?;
        if original.identity != data.identity
            || original.erase_epoch != data.erase_epoch
            || original.state_revision != data.state_revision
            || original.assets != data.assets
            || Witness::read(&source)? != original
        {
            return Err(Error::Changed);
        }
        let slot = Slot {
            id,
            release: manifest.release,
            signed_manifest: hash(&signed),
            data,
        };
        let launch = self.verify(&slot, now)?;
        state.pending = Some(Staged { slot, original });
        self.commit(&state)?;
        Ok(launch)
    }
    fn verify(&self, slot: &Slot, now: u64) -> Result<Launch> {
        let home = slot.home(&self.root)?;
        let signed = limited(&home.join("package.json"))?;
        if hash(&signed) != slot.signed_manifest {
            return Err(Error::Signature);
        }
        let app = home.join("app");
        let manifest =
            serde_json::from_slice::<Offer>(&signed)?.verify(&self.package_key, now, 0, &app)?;
        if manifest.release != slot.release {
            return Err(Error::Target);
        }
        let profile = slot.profile(&self.root)?;
        let check = Witness::read(&profile)?;
        if check.identity != slot.data.identity
            || check.erase_epoch < slot.data.erase_epoch
            || check.state_revision < slot.data.state_revision
            || check.assets != slot.data.assets
        {
            return Err(Error::Changed);
        }
        Ok(Launch {
            exe: app.join(&slot.release.program),
            app,
            profile,
            release: slot.release.clone(),
        })
    }

    /// Trial boot is supplied by a local harness. The trial never receives an
    /// online link or a browser automation grant, only its own synthetic copy.
    pub fn trial(&self, now: u64, boot: impl FnOnce(&Launch) -> Result<()>) -> Result<Launch> {
        let mut state = self.read()?;
        let mut batch = state.pending.take().ok_or(Error::Missing)?;
        let source = self.initial(&state)?;
        let result = (|| {
            let launch = self.verify(&batch.slot, now)?;
            if Witness::read(&source)? != batch.original
                || Witness::read(&launch.profile)? != batch.slot.data
            {
                return Err(Error::Changed);
            }
            boot(&launch)?;
            self.verify(&batch.slot, now)?;
            if Witness::read(&source)? != batch.original {
                return Err(Error::Changed);
            }
            batch.slot.data = Witness::read(&launch.profile)?;
            Ok(launch)
        })();
        if result.is_ok() {
            state.highest = batch.slot.release.sequence;
            state.previous = state.active.replace(batch.slot);
        } else {
            state.failed.push(batch.slot);
        }
        self.commit(&state)?;
        result
    }

    /// Opening an unfinished attempt archives it for inspection. There is no
    /// automatic relaunch of the failed program and no version-floor reset.
    pub fn recover(&self, now: u64) -> Result<Decision> {
        let Ok(mut state) = self.read() else {
            return Ok(Decision::Offline);
        };
        if let Some(batch) = state.pending.take() {
            state.failed.push(batch.slot);
            self.commit(&state)?;
        }
        let Some(active) = state.active.as_ref() else {
            return Ok(Decision::Offline);
        };
        if let Ok(current) = self.verify(active, now) {
            return Ok(Decision::Trusted(current));
        }
        let Some(prior) = state.previous.as_ref() else {
            return Ok(Decision::Offline);
        };
        let Ok(old) = self.verify(prior, now) else {
            return Ok(Decision::Offline);
        };
        let Ok(new_profile) = active.profile(&self.root) else {
            return Ok(Decision::Offline);
        };
        let Ok(latest) = Witness::read(&new_profile) else {
            return Ok(Decision::Offline);
        };
        let previous = Witness::read(&old.profile)?;
        if latest.identity != previous.identity || latest.erase_epoch != previous.erase_epoch {
            return Ok(Decision::Offline);
        }
        if let Some(failed) = state.active.take() {
            state.failed.push(failed)
        }
        state.active = state.previous.take();
        self.commit(&state)?;
        Ok(Decision::RolledBack(old))
    }
}
