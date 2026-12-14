use super::{Error, Path, Result, Scope, http_url};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use url::Url;

#[derive(Copy, Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Category {
    Video,
    Audio,
    Image,
    Document,
    Archive,
    #[default]
    Other,
}
impl Category {
    pub fn classify(mime: &str, path: &str) -> Self {
        let ext = Path::new(path)
            .extension()
            .and_then(|v| v.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let mime = mime.to_ascii_lowercase();
        if mime.starts_with("image/") {
            return Self::Image;
        }
        if mime.starts_with("video/") {
            return Self::Video;
        }
        if mime.starts_with("audio/") {
            return Self::Audio;
        }
        if mime.starts_with("text/") || mime.contains("pdf") || mime.contains("officedocument") {
            return Self::Document;
        }
        if mime.contains("zip") || mime.contains("compressed") || mime.contains("x-tar") {
            return Self::Archive;
        }
        match ext.as_str() {
            "mp4" | "webm" | "mov" | "mkv" | "m4v" | "avi" | "m3u8" | "ts" | "mpd" => Self::Video,
            "mp3" | "flac" | "aac" | "wav" | "m4a" | "opus" | "oga" | "ogg" => Self::Audio,
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "avif" | "bmp" | "ico" => Self::Image,
            "txt" | "csv" | "md" | "json" | "doc" | "docx" | "ppt" | "pptx" | "xls" | "xlsx"
            | "pdf" | "epub" => Self::Document,
            "zip" | "rar" | "gz" | "tgz" | "7z" | "xz" | "bz2" | "tar" | "zst" => Self::Archive,
            _ => Self::Other,
        }
    }
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Resource {
    pub id: u64,
    pub scope: Scope,
    pub tab: u64,
    pub document: u64,
    pub url: String,
    pub name: String,
    pub mime: String,
    pub status: u16,
    pub size: u64,
    pub category: Category,
    pub seen: usize,
}
#[derive(Default, Clone, Debug)]
pub struct Filter<'a> {
    pub query: &'a str,
    pub category: Option<Category>,
    pub min_size: u64,
    pub max_size: Option<u64>,
    pub format: &'a str,
}

#[derive(Default)]
pub struct Resources {
    items: VecDeque<Resource>,
    next: u64,
    protection: HashMap<(Scope, u64, u64), (u64, bool)>,
}
impl Resources {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Entering protected playback, authentication or a call clears the
    /// document's observations. After release only new observations qualify.
    /// A draft created before the transition cannot regain its permission.
    pub fn protect(&mut self, scope: Scope, tab: u64, document: u64, restricted: bool) -> usize {
        let key = (scope, tab, document);
        if !restricted {
            if let Some((_, closed)) = self.protection.get_mut(&key) {
                *closed = false;
            }
            return 0;
        }
        let entry = self.protection.entry(key).or_default();
        if !entry.1 {
            entry.0 = entry.0.saturating_add(1);
        }
        entry.1 = true;
        self.clear(scope, tab, document)
    }

    pub fn access(&self, scope: Scope, tab: u64, document: u64) -> Option<u64> {
        let (revision, closed) = self
            .protection
            .get(&(scope, tab, document))
            .copied()
            .unwrap_or_default();
        (!closed && revision < u64::MAX).then_some(revision)
    }

    pub fn tracking(&self) -> bool {
        !self.items.is_empty() || !self.protection.is_empty()
    }

    pub fn retain_documents(&mut self, mut live: impl FnMut(Scope, u64, u64) -> bool) {
        self.items.retain(|r| live(r.scope, r.tab, r.document));
        self.protection.retain(|&(s, t, d), _| live(s, t, d));
    }

    /// Metadata only. No speculative fetching or persistent history. A missing
    /// auth signal is never permission to start a public transfer.
    pub fn observe(
        &mut self,
        scope: Scope,
        tab: u64,
        document: u64,
        data: &Value,
        private: bool,
    ) -> Result<bool> {
        if tab == 0
            || document == 0
            || private
            || self.access(scope, tab, document).is_none()
            || ["sensitive", "private", "incognito", "temporary", "excluded"]
                .iter()
                .any(|key| data.get(key).is_some_and(|v| v != false && !v.is_null()))
        {
            return Ok(false);
        }
        if data
            .get("auth")
            .and_then(Value::as_str)
            .is_some_and(|v| !matches!(v, "unknown" | "public" | "none"))
        {
            return Ok(false);
        }
        let status = data["status"].as_u64().unwrap_or_default();
        if data["method"] != "GET" || !(200..300).contains(&status) {
            return Ok(false);
        }
        let url = data["url"].as_str().ok_or(Error::Invalid("资源缺少地址"))?;
        if http_url(url).is_err() {
            return Ok(false);
        }
        let parsed = Url::parse(url).map_err(|_| Error::Invalid("资源网址"))?;
        let mime = data["mime"]
            .as_str()
            .unwrap_or_default()
            .split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        if mime.len() > 255 || mime.chars().any(char::is_control) {
            return Ok(false);
        }
        let size = data["size"].as_u64().unwrap_or_default();
        if let Some(old) = self
            .items
            .iter_mut()
            .find(|v| v.scope == scope && v.tab == tab && v.document == document && v.url == url)
        {
            old.seen = old.seen.saturating_add(1);
            old.size = old.size.max(size);
            if !mime.is_empty() {
                old.category = Category::classify(&mime, parsed.path());
                old.mime = mime;
            }
            return Ok(false);
        }
        let name = parsed
            .path_segments()
            .and_then(|mut s| s.next_back())
            .filter(|v| !v.is_empty())
            .unwrap_or("download")
            .to_owned();
        let category = Category::classify(&mime, parsed.path());
        if self.items.len() >= 2048 {
            self.items.pop_front();
        }
        self.next = self.next.checked_add(1).ok_or(Error::Damaged)?;
        self.items.push_back(Resource {
            id: self.next,
            scope,
            tab,
            document,
            url: url.into(),
            name,
            mime,
            status: status as u16,
            size,
            category,
            seen: 1,
        });
        Ok(true)
    }
    pub fn iter(
        &self,
        scope: Scope,
        tab: u64,
        document: u64,
    ) -> impl DoubleEndedIterator<Item = &Resource> {
        self.items
            .iter()
            .filter(move |r| r.scope == scope && r.tab == tab && r.document == document)
    }
    pub fn keep(&mut self, mut permitted: impl FnMut(&Resource) -> bool) {
        self.items.retain(|r| permitted(r));
    }
    pub fn list(&self, scope: Scope, tab: u64, document: u64) -> Vec<Resource> {
        self.find(scope, tab, document, Filter::default())
    }
    pub fn find(&self, scope: Scope, tab: u64, document: u64, filter: Filter<'_>) -> Vec<Resource> {
        let query = filter.query.to_lowercase();
        let format = filter.format.trim_start_matches('.').to_ascii_lowercase();
        self.items
            .iter()
            .filter(|r| {
                r.scope == scope
                    && r.tab == tab
                    && r.document == document
                    && filter.category.is_none_or(|c| r.category == c)
                    && r.size >= filter.min_size
                    && filter.max_size.is_none_or(|v| r.size <= v)
                    && (format.is_empty()
                        || r.name.to_ascii_lowercase().ends_with(&format!(".{format}"))
                        || r.mime == format)
                    && (r.url.to_lowercase().contains(&query) || r.mime.contains(&query))
            })
            .cloned()
            .collect()
    }
    pub fn clear(&mut self, scope: Scope, tab: u64, document: u64) -> usize {
        let n = self.items.len();
        self.items
            .retain(|r| r.scope != scope || r.tab != tab || r.document != document);
        n - self.items.len()
    }
    pub fn clear_environment(&mut self, environment: u64) -> usize {
        let n = self.items.len();
        self.items.retain(|r| r.scope.environment != environment);
        n - self.items.len()
    }
}
