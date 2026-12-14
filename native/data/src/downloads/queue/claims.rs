//! The native browser sends only the digest of its original URL. Never pass
//! URLs, auth state, or another workspace's decisions back to the renderer.
use super::{Error, HashMap, HashSet, Phase, Queue, Result, Scope, State, hash};
use sha2::{Digest, Sha256};

const MAX_PER_SCOPE: usize = 2048;
const MAX_NATIVE: usize = 256;

pub struct DownloadBlocks {
    pub revision: u64,
    pub by_scope: HashMap<Scope, Vec<String>>,
    pub limited: HashSet<Scope>,
}

fn digest(url: &str) -> [u8; 32] {
    Sha256::digest(url.as_bytes()).into()
}

impl State {
    pub fn touch_claims(&mut self) {
        self.claim_version = self.claim_version.wrapping_add(1).max(1);
    }

    // Scope and original URL are immutable for a job. Cache the hash only
    // while a job can still be resumed, avoiding any work on chunk updates.
    pub fn sync_claim(&mut self, id: u64) {
        let was_busy = self.claims.get(&id).is_some_and(|v| v.1 != Phase::Paused);
        if let Some(e) = self.jobs.get(&id).filter(|e| {
            matches!(
                e.job.phase,
                Phase::Queued | Phase::Running | Phase::Paused | Phase::Verifying
            )
        }) {
            if let Some(claim) = self.claims.get_mut(&id) {
                if claim.1 == e.job.phase {
                    return;
                }
                claim.1 = e.job.phase;
            } else {
                self.claims
                    .insert(id, (e.job.scope, e.job.phase, hash(&e.job.url)));
            }
        } else if self.claims.remove(&id).is_none() {
            return;
        }
        let busy = self.claims.get(&id).is_some_and(|v| v.1 != Phase::Paused);
        self.pending_claims = self.pending_claims + usize::from(busy) - usize::from(was_busy);
        self.touch_claims();
    }

    pub fn native_blocks(&self, owner: Scope, url: &str) -> bool {
        self.native
            .get(&owner)
            .is_some_and(|set| set.contains(&digest(url)))
    }
}

impl Queue {
    /// Replace a scope's in-memory set of active browser downloads. A native
    /// transfer that crossed a queued admission takes precedence over the
    /// public task. Keep the latter's valid parts for an explicit retry.
    pub fn replace_native(&self, owner: Scope, hashes: &[[u8; 32]]) -> Result<usize> {
        if hashes.len() > MAX_NATIVE || hashes.contains(&[0; 32]) {
            return Err(Error::Invalid("网页下载标识无效"));
        }
        let mut state = self.driver.shared.lock()?;
        if hashes.is_empty() {
            state.native.remove(&owner);
            return Ok(0);
        }
        if state.revoked.contains(&owner) {
            return Err(Error::Denied);
        }
        let set: HashSet<_> = hashes.iter().copied().collect();
        if state.native.get(&owner) == Some(&set) {
            return Ok(0);
        }
        state.native.insert(owner, set.clone());
        let result = state.pause_jobs(
            |j| j.scope == owner && set.contains(&digest(&j.url)),
            "同一地址的网页下载已开始，队列保留现有片段",
        );
        self.driver.shared.wake.notify_one();
        result
    }

    /// Sorted complete replacements, including explicit knowledge of
    /// truncation. Suppress updates while busy or if only progress changed.
    pub fn public_download_blocks(&self, seen: u64) -> Option<DownloadBlocks> {
        let state = self.driver.shared.state.try_lock().ok()?;
        if state.claim_version == seen {
            return None;
        }
        let mut sets: HashMap<Scope, HashSet<String>> = HashMap::new();
        let mut limited = HashSet::new();
        let mut add = |scope: Scope, key: &str| {
            if state.revoked.contains(&scope) || limited.contains(&scope) {
                return;
            }
            let set = sets.entry(scope).or_default();
            if set.len() < MAX_PER_SCOPE {
                set.insert(key.to_owned());
            } else if !set.contains(key) {
                limited.insert(scope);
            }
        };
        for (scope, phase, key) in state.claims.values().rev() {
            if phase.active() {
                add(*scope, key);
            }
        }
        for (scope, key) in &state.handed_off {
            add(*scope, key);
        }
        for priority in [Phase::Queued, Phase::Paused] {
            for (scope, phase, key) in state.claims.values().rev() {
                if *phase == priority {
                    add(*scope, key);
                }
            }
        }
        let revision = state.claim_version;
        drop(state);
        let by_scope = sets
            .into_iter()
            .map(|(scope, set)| {
                let mut keys: Vec<_> = set.into_iter().collect();
                keys.sort_unstable();
                (scope, keys)
            })
            .collect();
        Some(DownloadBlocks {
            revision,
            by_scope,
            limited,
        })
    }
}
