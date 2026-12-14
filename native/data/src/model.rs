use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::time::{SystemTime, UNIX_EPOCH};
use url::Url;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("资料库正在使用，请稍后重试")]
    Busy,
    #[error("资料版本更新，当前版本不能写入")]
    Future,
    #[error("资料结构或校验值异常，原件已保留")]
    Damaged,
    #[error("记录已被修改、删除或不属于此工作区，请刷新")]
    Conflict,
    #[error("资料不允许在该范围使用")]
    Denied,
    #[error("预览后来源已变化，请重新核对")]
    Changed,
    #[error("输入不合法 · {0}")]
    Invalid(&'static str),
    #[error("资料库操作失败，保留原有数据后重试")]
    Database(#[source] rusqlite::Error),
    #[error("无法访问文件 · {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON 格式错误 · {0}")]
    Json(#[from] serde_json::Error),
}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        use rusqlite::ErrorCode::*;
        match e.sqlite_error_code() {
            Some(DatabaseBusy | DatabaseLocked) => Self::Busy,
            Some(DatabaseCorrupt | NotADatabase) => Self::Damaged,
            _ => Self::Database(e),
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(i64::MAX as u128) as i64
}
pub(crate) fn hash(value: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(value.as_ref()))
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Ord, PartialOrd,
)]
pub struct Scope {
    pub workspace: u64,
    pub environment: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(i64)]
pub enum Kind {
    Bookmark = 1,
    History = 2,
    #[default]
    Note = 3,
    Excerpt = 4,
    Source = 5,
    Task = 6,
    Snapshot = 7,
    Download = 8,
}
impl Kind {
    pub(crate) fn parse(value: i64) -> rusqlite::Result<Self> {
        Ok(match value {
            1 => Self::Bookmark,
            2 => Self::History,
            3 => Self::Note,
            4 => Self::Excerpt,
            5 => Self::Source,
            6 => Self::Task,
            7 => Self::Snapshot,
            8 => Self::Download,
            _ => return Err(rusqlite::Error::IntegralValueOutOfRange(3, value)),
        })
    }
}

/// Set id=version=0 to insert. Edits must return both fields unchanged.
/// A temporary host must *not* submit its data. Private/excluded are a second line of defence.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    pub id: u64,
    pub version: u64,
    pub scope: Scope,
    pub kind: Kind,
    pub title: String,
    pub url: String,
    pub body: String,
    pub anchor: String,
    pub tab: u64,
    pub document: u64,
    pub created_ms: i64,
    pub updated_ms: i64,
    pub folder: String,
    pub position: i64,
    pub private: bool,
    pub excluded: bool,
}

impl Record {
    pub(crate) fn validated(&self) -> Result<Self> {
        if self.private || self.excluded {
            return Err(Error::Denied);
        }
        if [
            self.id,
            self.version,
            self.scope.workspace,
            self.scope.environment,
            self.tab,
            self.document,
        ]
        .iter()
        .any(|v| *v > i64::MAX as u64)
            || (self.id == 0) != (self.version == 0)
        {
            return Err(Error::Invalid("记录标识或版本"));
        }
        for (s, max) in [
            (&self.title, 8_192),
            (&self.folder, 4_096),
            (&self.anchor, 65_536),
            (&self.url, 32_768),
            (&self.body, 4 * 1024 * 1024),
        ] {
            if s.len() > max || s.contains('\0') {
                return Err(Error::Invalid("字段过长或存在空字符"));
            }
        }
        if self.created_ms < 0 || self.updated_ms < 0 {
            return Err(Error::Invalid("时间"));
        }
        if self.kind == Kind::History && (!self.body.is_empty() || !self.anchor.is_empty()) {
            return Err(Error::Invalid("历史条目不能附带正文或选段"));
        }
        let mut row = self.clone();
        if !self.url.is_empty()
            || matches!(self.kind, Kind::Bookmark | Kind::History | Kind::Source)
        {
            if self.kind != Kind::Bookmark || !internal_route(&self.url) {
                row.url = safe_link(&self.url)?;
            }
            if self.title == self.url {
                row.title = row.url.clone();
            }
        }
        Ok(row)
    }
}

pub(crate) fn internal_route(url: &str) -> bool {
    matches!(
        url,
        "zhi://newtab"
            | "zhi://settings"
            | "zhi://bookmarks"
            | "zhi://commands"
            | "zhi://downloads"
            | "zhi://extensions"
            | "zhi://history"
            | "zhi://shortcuts"
            | "zhi://themes"
    )
}

pub(crate) fn link_hash(kind: i64, url: &str) -> String {
    hash(format!("removed/{kind}/{url}"))
}

/// Never opens the link. Preserve unrecognised parameters, strip known bearer material.
/// Callers that need the exact original for a transfer must reject modified URLs.
pub fn safe_link(raw: &str) -> Result<String> {
    if raw.len() > 32_768
        || raw.trim() != raw
        || raw.chars().any(char::is_control)
        || !raw
            .split_once("://")
            .is_some_and(|(_, rest)| !rest.is_empty() && !rest.starts_with('/'))
        || raw.contains('\\')
    {
        return Err(Error::Invalid("网址"));
    }
    let mut u = Url::parse(raw).map_err(|_| Error::Invalid("网址"))?;
    if !matches!(u.scheme(), "https" | "http")
        || u.host().is_none()
        || !u.username().is_empty()
        || u.password().is_some()
    {
        return Err(Error::Denied);
    }
    let sensitive = |name: &str| {
        let name = name.to_ascii_lowercase();
        matches!(
            name.as_str(),
            "key"
                | "sig"
                | "token"
                | "code"
                | "secret"
                | "password"
                | "pass"
                | "passwd"
                | "auth"
                | "authorization"
                | "apikey"
                | "api_key"
                | "session"
                | "sessionid"
                | "credential"
                | "authkey"
                | "signature"
                | "jwt"
                | "cookie"
                | "ticket"
                | "samlresponse"
        ) || name.ends_with("token")
            || name.ends_with("_key")
            || name.starts_with("x-amz-")
            || name.starts_with("x-goog-")
    };
    let sensitive_query =
        |v: &str| url::form_urlencoded::parse(v.as_bytes()).any(|(key, _)| sensitive(&key));
    if u.query().is_some_and(sensitive_query)
        || u.fragment().is_some_and(|v| {
            // Hash-router applications can place an entire path before
            // the first parameter. Preserve ordinary page anchors.
            sensitive_query(v) || v.split_once('?').is_some_and(|(_, q)| sensitive_query(q))
        })
    {
        u.set_query(None);
        u.set_fragment(None);
        Ok(u.to_string())
    } else {
        Ok(raw.to_owned())
    }
}

#[derive(Clone, Debug, Default)]
pub struct Search<'a> {
    pub scope: Scope,
    pub kind: Option<Kind>,
    pub query: &'a str,
    pub site: Option<&'a str>,
    pub since_ms: Option<i64>,
    pub before_ms: Option<i64>,
    pub offset: usize,
    pub limit: usize,
}
