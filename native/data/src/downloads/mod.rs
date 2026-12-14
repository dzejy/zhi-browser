//! Public HTTP(S) transfers only. CEF owns authenticated, private, redirected,
//! signed and POST flows. No ambient browser cookies or system proxy fallback.
use crate::{Error, Result, Scope, safe_link};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use url::Url;

mod external;
mod files;
mod preset;
mod queue;
mod resources;
mod state;
mod transport;
pub use external::{Dispatch, Downloader, ExternalPreview, Handoff};
pub use preset::{Defaults, Organize};
pub use queue::{DownloadBlocks, Queue, QueueDelta, VerifiedDownload};
pub use resources::{Category, Filter, Resource, Resources};

/// For a user-requested 'show in folder' on a completed CEF download.
/// No UNC probe, URL resolution, file execution, or implicit content read.
pub fn check_native_file(path: &Path) -> Result<()> {
    crate::local_path::check(path)?;
    if !files::plain(path)?.is_file() {
        return Err(Error::Invalid("文件已移走或无法访问"));
    }
    Ok(())
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Route {
    Direct,
    Proxy(String),
    #[default]
    Blocked,
}
impl Route {
    fn check(&self) -> Result<()> {
        if let Self::Proxy(endpoint) = self {
            let value = endpoint
                .strip_prefix("http://127.0.0.1:")
                .or_else(|| endpoint.strip_prefix("socks5://127.0.0.1:"))
                .ok_or(Error::Invalid("仅可使用已核对的本机 HTTP 或 SOCKS5 代理"))?;
            if !value
                .parse::<u16>()
                .is_ok_and(|port| port != 0 && port.to_string() == value)
            {
                return Err(Error::Invalid("代理端口无效"));
            }
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct Binding {
    revision: u64,
    route: Route,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Request {
    pub scope: Scope,
    pub tab: u64,
    pub document: u64,
    pub url: String,
    pub directory: PathBuf,
    #[serde(default)]
    pub organize: Organize,
    pub name: String,
    pub public: bool,
    pub private: bool,
    /// Never permit Direct for jobs from a strict environment.
    pub strict: bool,
    pub threads: usize,
    pub retries: usize,
    pub priority: i16,
    pub expected_sha256: String,
    pub limit_bps: u64,
    /// Maximum file length. Zero selects the local default.
    pub max_bytes: u64,
}
#[derive(Copy, Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Queued,
    Running,
    Paused,
    Verifying,
    Completed,
    Failed,
    Changed,
    Cancelled,
}
impl Phase {
    pub fn active(self) -> bool {
        matches!(self, Self::Running | Self::Verifying)
    }
    pub fn finished(self) -> bool {
        matches!(self, Self::Completed | Self::Cancelled)
    }
}
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Pause,
    Resume,
    Cancel,
    Retry,
    Restart,
    Forget,
    Priority(i16),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Part {
    pub index: usize,
    pub start: u64,
    pub end: Option<u64>,
    pub written: u64,
    pub sha256: String,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
    pub id: u64,
    pub scope: Scope,
    pub tab: u64,
    pub document: u64,
    pub revision: u64,
    pub url: String,
    pub name: String,
    pub path: PathBuf,
    pub category: Category,
    pub phase: Phase,
    pub priority: i16,
    pub received: u64,
    pub total: Option<u64>,
    pub speed: u64,
    pub error: String,
    pub sha256: String,
    pub attempts: usize,
    pub parts: Vec<Part>,
    pub created_ms: i64,
    pub updated_ms: i64,
    pub resumable: bool,
    #[serde(default)]
    pub recovery_from: Option<PathBuf>,
}
impl Job {
    pub fn unconfirmed_file(&self) -> bool {
        matches!(self.phase, Phase::Paused | Phase::Failed)
            && !self.sha256.is_empty()
            && self.total == Some(self.received)
    }
    pub(super) fn owns_path(&self, path: &Path) -> bool {
        let key = path.to_string_lossy().to_lowercase();
        self.path.to_string_lossy().to_lowercase() == key
            || self
                .recovery_from
                .as_ref()
                .is_some_and(|old| old.to_string_lossy().to_lowercase() == key)
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Entry {
    job: Job,
    request: Request,
    etag: String,
    generation: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Rule {
    Extension(String),
    Site(String),
    Environment,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Destination {
    pub directory: PathBuf,
    pub rule: Rule,
}

fn http_url(raw: &str) -> Result<Url> {
    if safe_link(raw)? != raw || raw.contains(['\r', '\n', '"', '<', '>', ' ']) {
        return Err(Error::Denied);
    }
    let u = Url::parse(raw).map_err(|_| Error::Invalid("下载网址"))?;
    if u.fragment().is_some() {
        return Err(Error::Denied);
    }
    Ok(u)
}

impl Request {
    pub fn validate_public(&self) -> Result<()> {
        self.validate()
    }

    /// Untrusted URL tails are suggestions only. No path separator, device
    /// name, bidi control, encoded dot or Windows alternate data stream.
    pub fn suggested_name(raw: &str) -> Result<String> {
        let url = http_url(raw)?;
        let name = url
            .path_segments()
            .and_then(|mut v| v.next_back())
            .unwrap_or_default();
        if files::check_name(name).is_ok() {
            Ok(name.to_owned())
        } else {
            Ok("download".into())
        }
    }
    fn validate(&self) -> Result<()> {
        if !self.public
            || self.private
            || self.scope.environment > i64::MAX as u64
            || self.scope.workspace > i64::MAX as u64
        {
            return Err(Error::Denied);
        }
        http_url(&self.url)?;
        if self.threads > 8
            || self.retries > 5
            || (!self.expected_sha256.is_empty()
                && (self.expected_sha256.len() != 64
                    || !self.expected_sha256.bytes().all(|v| v.is_ascii_hexdigit())))
        {
            return Err(Error::Invalid("分片数、重试上限或 SHA-256 校验值无效"));
        }
        files::check_name(&self.name)?;
        Ok(())
    }
    fn ceiling(&self) -> u64 {
        if self.max_bytes == 0 {
            64 * 1024 * 1024 * 1024
        } else {
            self.max_bytes.min(i64::MAX as u64)
        }
    }
}
