//! Input parsing never executes a script. Scope matching always runs a second
//! time against the live origin immediately before a dispatch.
use super::{crx, theme};
use crate::model::{Fallible, Id};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    path::{Path, PathBuf},
};
use url::{Host, Url};

pub const MAX_JS: usize = 180 * 1024;
pub const MAX_CSS: usize = 60 * 1024;
pub const MAX_LIST: usize = 2048;
pub const MAX_PACKAGES: usize = 32;
pub const MAX_STORE: usize = 64 * 1024;
pub const MAX_ADDON: usize = 448 * 1024;

pub fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub fn origin(raw: &str) -> Option<String> {
    let u = Url::parse(raw).ok()?;
    if !matches!(u.scheme(), "http" | "https")
        || u.host().is_none()
        || u.password().is_some()
        || !u.username().is_empty()
    {
        return None;
    }
    Some(u.origin().ascii_serialization())
}
pub fn host(raw: &str) -> Option<String> {
    Url::parse(raw).ok()?.host_str().map(str::to_owned)
}
pub fn matches_host(rule: &str, host: &str) -> bool {
    host == rule || host.strip_suffix(rule).is_some_and(|p| p.ends_with('.'))
}
pub(super) fn domain(raw: &str) -> Fallible<String> {
    let normalized = raw
        .trim_start_matches("*.")
        .trim_end_matches('.')
        .to_lowercase();
    let value = Host::parse(&normalized)
        .map_err(|_| "域名格式不正确")?
        .to_string();
    if value.is_empty()
        || value.len() > 253
        || !value.contains('.')
        || value.split('.').any(|part| {
            part.is_empty()
                || part.len() > 63
                || part.starts_with('-')
                || part.ends_with('-')
                || !part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
    {
        return Err("请填写完整域名，不要加协议、端口或路径".into());
    }
    Ok(value)
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Filter {
    pub on: bool,
    pub blocked: Vec<String>,
    pub exceptions: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resource_exceptions: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub advanced: Vec<String>,
}
impl Filter {
    pub fn explain(
        &self,
        site: &str,
        resource: &str,
        extensions: &[&[String]],
    ) -> Fallible<String> {
        let (kind, raw) = resource
            .trim()
            .split_once(' ')
            .unwrap_or(("other", resource.trim()));
        let url = if kind == "other" && raw == resource.trim() {
            None
        } else {
            if !matches!(
                kind,
                "image" | "script" | "font" | "style" | "xhr" | "media" | "other"
            ) || raw.len() > 8192
                || raw.contains(char::is_whitespace)
            {
                return Err("请用资源类型加空格和测试网址".into());
            }
            Some(
                url::Url::parse(raw)
                    .ok()
                    .filter(|u| {
                        matches!(u.scheme(), "http" | "https")
                            && u.username().is_empty()
                            && u.password().is_none()
                            && u.fragment().is_none()
                    })
                    .ok_or("请使用无账号和片段的测试网址")?,
            )
        };
        let host = domain(
            url.as_ref()
                .and_then(|u| u.host_str())
                .unwrap_or(resource.trim()),
        )?;
        let matched = |items: &[String], name: &str| {
            items
                .iter()
                .filter(|v| matches_host(v, name))
                .max_by_key(|v| v.len())
                .cloned()
        };
        let site = site.trim_end_matches('.');
        let source = matched(&self.exceptions, site);
        let allow = matched(&self.resource_exceptions, &host);
        let deny = matched(&self.blocked, &host);
        let count = extensions
            .iter()
            .filter(|v| matched(v, &host).is_some())
            .count();
        let reason = if let Some(v) = source {
            format!("放行 · 网站例外 {v}")
        } else if let Some(v) = allow {
            format!("放行 · 资源例外 @@||{v}^")
        } else if let Some(v) = deny {
            format!("拦截 · 域名规则 ||{v}^")
        } else if count > 0 {
            "拦截 · 扩展规则".to_string()
        } else {
            match super::advanced::Policy::compile(&self.advanced)?.apply(raw, kind, true) {
                super::advanced::Action::Block => "拦截 · 高级规则".to_string(),
                super::advanced::Action::Rewrite(_) => "清理指定统计参数".to_string(),
                _ => "放行 · 无匹配".to_string(),
            }
        };
        Ok(format!("{host} → {reason} · 命中 {count} 个扩展"))
    }
    pub fn edit_text(&self) -> String {
        self.blocked
            .iter()
            .map(|domain| format!("||{domain}^"))
            .chain(
                self.resource_exceptions
                    .iter()
                    .map(|domain| format!("@@||{domain}^")),
            )
            .chain(self.advanced.iter().cloned())
            .collect::<Vec<_>>()
            .join(" ")
    }
    pub fn parse(text: &str, allow: &str) -> Fallible<Self> {
        let mut blocked = BTreeSet::new();
        let mut exceptions = BTreeSet::new();
        let mut resource_exceptions = BTreeSet::new();
        let mut advanced = BTreeSet::new();
        for (list, whitelist) in [(text, false), (allow, true)] {
            if list.len() > 256 * 1024 {
                return Err("规则文本超过 256 KiB".into());
            }
            for (line_no, source) in list.lines().enumerate() {
                let source = source.trim();
                if source.starts_with('!') || source.starts_with("[Adblock Plus") {
                    continue;
                }
                // Do not turn an unsupported cosmetic rule into a whole-domain block.
                let line = match source.split_once('#') {
                    Some((prefix, _))
                        if prefix.is_empty() || prefix.ends_with(char::is_whitespace) =>
                    {
                        prefix.trim()
                    }
                    Some(_) => {
                        return Err(format!("第 {} 行包含元素过滤或非域名语法", line_no + 1));
                    }
                    None => source.trim(),
                };
                if line.is_empty() {
                    continue;
                }
                let line = match line.split_once(char::is_whitespace) {
                    Some(("0.0.0.0" | "127.0.0.1" | "::" | "::1", rest)) if !whitelist => {
                        rest.trim()
                    }
                    _ => line,
                };
                for part in line.split_whitespace() {
                    if !whitelist && (part.starts_with("block:") || part.starts_with("strip:")) {
                        advanced.insert(part.to_owned());
                        continue;
                    }
                    for raw in part
                        .split(|ch: char| ",;，；、".contains(ch))
                        .filter(|s| !s.is_empty())
                    {
                        let except = raw.starts_with("@@");
                        let document =
                            except && raw.starts_with("@@||") && raw.ends_with("^$document");
                        let entry = if document {
                            raw.strip_suffix("$document").unwrap_or(raw)
                        } else {
                            raw
                        };
                        let entry = entry.strip_prefix("@@").unwrap_or(entry);
                        let entry = entry
                            .strip_prefix("||")
                            .and_then(|s| s.strip_suffix('^'))
                            .unwrap_or(entry);
                        let value = domain(entry)
                            .map_err(|e| format!("第 {} 行无法识别。{}", line_no + 1, e))?;
                        if whitelist || document {
                            exceptions.insert(value);
                        } else if except {
                            resource_exceptions.insert(value);
                        } else {
                            blocked.insert(value);
                        }
                        if blocked.len() + exceptions.len() + resource_exceptions.len() > MAX_LIST {
                            return Err("每个环境最多保存 2048 个拦截与例外域名".into());
                        }
                    }
                }
            }
        }
        let advanced = advanced.into_iter().collect::<Vec<_>>();
        super::advanced::Policy::compile(&advanced)?;
        Ok(Self {
            on: !blocked.is_empty() || !advanced.is_empty(),
            advanced,
            blocked: blocked.into_iter().collect(),
            exceptions: exceptions.into_iter().collect(),
            resource_exceptions: resource_exceptions.into_iter().collect(),
        })
    }
    pub fn valid(&self) -> bool {
        super::advanced::Policy::compile(&self.advanced).is_ok()
            && self.blocked.len() + self.exceptions.len() + self.resource_exceptions.len()
                <= MAX_LIST
            && self
                .blocked
                .iter()
                .chain(&self.exceptions)
                .chain(&self.resource_exceptions)
                .all(|s| domain(s).as_ref() == Ok(s))
    }
}

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Debug)]
pub enum Kind {
    User,
    Style,
    Manifest,
}
impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::User => "用户脚本",
            Self::Style => "页面样式",
            Self::Manifest => "清单兼容模式",
        }
    }
}
#[derive(Clone, Serialize, Deserialize)]
pub struct AddonPanel {
    pub html: String,
    pub files: BTreeMap<String, String>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Addon {
    pub popup: Option<AddonPanel>,
    pub options: Option<AddonPanel>,
    pub worker: Option<String>,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Bundle {
    pub kind: Kind,
    pub title: String,
    pub version: String,
    pub source: String,
    pub description: String,
    pub digest: String,
    pub js: String,
    pub css: String,
    pub matches: Vec<String>,
    pub excluded: Vec<String>,
    pub grants: Vec<String>,
    pub blocked: Vec<String>,
    pub timing: String,
    pub manifest: Option<Value>,
    pub messages: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<crx::Signature>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub addon: Option<Addon>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub network: Vec<String>,
}
impl Bundle {
    fn new(kind: Kind, name: &str) -> Self {
        Self {
            kind,
            title: clean(name, 72),
            source: String::new(),
            version: "本机".into(),
            description: String::new(),
            digest: String::new(),
            js: String::new(),
            css: String::new(),
            matches: vec![],
            excluded: vec![],
            grants: vec![],
            blocked: vec![],
            timing: "document-idle".into(),
            manifest: None,
            messages: BTreeMap::new(),
            signature: None,
            addon: None,
            network: vec![],
        }
    }
    pub fn matches_url(&self, url: &str) -> bool {
        origin(url).is_some()
            && self.matches.iter().any(|p| pattern(p, url))
            && !self.excluded.iter().any(|p| pattern(p, url))
    }
    pub fn sources(&self) -> Vec<(String, &str)> {
        let mut rows = vec![];
        if !self.js.is_empty() {
            rows.push(("页面代码".into(), self.js.as_str()))
        }
        if !self.css.is_empty() {
            rows.push(("页面样式".into(), self.css.as_str()))
        }
        if let Some(addon) = &self.addon {
            if let Some(worker) = &addon.worker {
                rows.push(("面板工作线程".into(), worker.as_str()))
            }
            for (label, panel) in [("工具弹窗", &addon.popup), ("选项页", &addon.options)] {
                if let Some(p) = panel {
                    rows.push((format!("{label}文档"), p.html.as_str()));
                    rows.extend(
                        p.files
                            .iter()
                            .map(|(name, text)| (format!("{label} · {name}"), text.as_str())),
                    );
                }
            }
        }
        rows
    }
    fn finish(mut self) -> Fallible<Self> {
        if self.title.is_empty() {
            return Err("请为规则起个名字".into());
        }
        if self.js.len() > MAX_JS || self.css.len() > MAX_CSS {
            return Err("单项上限为 180 KiB 代码和 60 KiB 样式".into());
        }
        if self.js.trim().is_empty()
            && self.css.trim().is_empty()
            && self.blocked.is_empty()
            && self.addon.is_none()
            && self.network.is_empty()
        {
            return Err("没有可安装的代码或样式".into());
        }
        if self.matches.is_empty() && self.kind != Kind::Manifest {
            self.matches.push("<all_urls>".into())
        }
        if self.matches.len() + self.excluded.len() > 96
            || self
                .matches
                .iter()
                .chain(&self.excluded)
                .any(|s| s.is_empty() || s.len() > 512 || s.chars().any(char::is_control))
        {
            return Err("网址规则过多或格式错误".into());
        }
        if self
            .matches
            .iter()
            .chain(&self.excluded)
            .any(|s| !valid_pattern(s))
        {
            self.blocked.push("包含不支持的匹配表达式".into());
        }
        if !matches!(self.timing.as_str(), "document-idle" | "document-end") {
            self.blocked
                .push(format!("不支持执行时机 {}", clean(&self.timing, 48)))
        }
        self.grants.sort();
        self.grants.dedup();
        self.blocked.sort();
        self.blocked.dedup();
        if self.grants.len() > 48 || self.blocked.len() > 64 {
            return Err("能力声明过多".into());
        }
        self.digest.clear();
        self.digest = digest(&serde_json::to_vec(&self).map_err(|_| "无法核对安装内容")?);
        Ok(self)
    }
    pub fn verify(&self) -> bool {
        let mut b = self.clone();
        b.digest.clear();
        b.js.len() <= MAX_JS
            && b.css.len() <= MAX_CSS
            && b.network.len() <= 128
            && b.network
                .iter()
                .all(|value| domain(value).is_ok_and(|s| s == *value))
            && (b.network.is_empty()
                || (b.kind == Kind::Manifest
                    && b.grants.iter().any(|v| v == "declarativeNetRequest")))
            && self.digest.len() == 64
            && serde_json::to_vec(&b).is_ok_and(|v| digest(&v) == self.digest)
    }
    /// An unpacked manifest or a userscript does not prove publisher identity.
    /// Check consistency only. Approval and storage never migrate to new code.
    pub fn can_replace(&self, previous: &Bundle) -> Fallible {
        if self.kind != previous.kind {
            return Err("类型与原项目不同，请单独安装".into());
        }
        if self.digest == previous.digest {
            return Err("内容与已安装版本一致，无需替换".into());
        }
        if !self.blocked.is_empty() {
            return Err("新版本需要尚未开放的能力，已保留当前版本".into());
        }
        match self.kind {
            Kind::Manifest => {
                let before = previous.manifest.as_ref().ok_or("缺少原清单")?;
                let after = self.manifest.as_ref().ok_or("缺少新清单")?;
                match (&previous.signature, &self.signature) {
                    (Some(old), Some(new))
                        if old.developer_hash == new.developer_hash
                            && old.id == new.id
                            && (!old.publisher || new.publisher) => {}
                    (None, None)
                        if before["key"] == after["key"]
                            && (!before["key"].is_null() || before["name"] == after["name"]) => {}
                    _ => return Err("扩展来源、发布签名或标识不一致，未替换原项目".into()),
                }
                let new = manifest_version(&self.version).ok_or("清单版本号无效")?;
                if manifest_version(&previous.version)
                    .is_some_and(|old| new < old || self.signature.is_some() && new == old)
                {
                    return Err("请选择较新的版本。旧版可从保留版本恢复".into());
                }
            }
            Kind::User => {
                if script_identity(&self.js) != script_identity(&previous.js) {
                    return Err("脚本名称或命名空间已更改，请核对来源或另行安装".into());
                }
            }
            Kind::Style => {}
        }
        Ok(())
    }
    pub fn inline(name: &str, source: &str, style: bool) -> Fallible<Self> {
        if source.trim().is_empty() {
            return Err("请先填写内容或选择本机文件".into());
        }
        let mut b = Self::new(if style { Kind::Style } else { Kind::User }, name);
        b.source = "本机输入".into();
        if style {
            b.css = source.to_owned();
        } else {
            b.js = source.to_owned();
            b.metadata()?;
        }
        b.finish()
    }
    fn metadata(&mut self) -> Fallible {
        let text = self.js.trim_start_matches('\u{feff}').trim_start();
        let Some(rest) = text.strip_prefix("// ==UserScript==") else {
            return Ok(());
        };
        let (header, _) = rest
            .split_once("// ==/UserScript==")
            .ok_or("用户脚本头缺少结束标记")?;
        if header.len() > 24 * 1024 {
            return Err("脚本元数据过长".into());
        }
        let mut no_grants = false;
        let mut single = BTreeSet::new();
        let mut resources = BTreeSet::new();
        for line in header.lines() {
            let Some(entry) = line
                .trim()
                .strip_prefix("//")
                .map(str::trim)
                .and_then(|t| t.strip_prefix('@'))
            else {
                continue;
            };
            let (key, value) = entry.split_once(char::is_whitespace).unwrap_or((entry, ""));
            let value = value.trim();
            if matches!(
                key,
                "version" | "namespace" | "name" | "name:zh-CN" | "run-at"
            ) && (!single.insert(key) || value.is_empty() || value.len() > 512)
            {
                return Err("脚本名称、命名空间、版本或执行时机重复或无效".into());
            }
            match key {
                "name" | "name:zh-CN" => self.title = clean(value, 72),
                "version" => self.version = clean(value, 40),
                "description" | "description:zh-CN" => self.description = clean(value, 200),
                "match" | "include" => self.matches.push(value.to_owned()),
                "exclude" | "exclude-match" => self.excluded.push(value.to_owned()),
                "run-at" => self.timing = value.to_owned(),
                "grant" if value == "none" => no_grants = true,
                "grant" => {
                    let raw = value
                        .strip_prefix("GM_")
                        .or_else(|| value.strip_prefix("GM."))
                        .unwrap_or("");
                    let compatibility = matches!(
                        value,
                        "GM_xmlhttpRequest"
                            | "GM.xmlHttpRequest"
                            | "GM.xmlhttpRequest"
                            | "GM_cookie"
                            | "GM.cookie"
                    );
                    if !compatibility
                        && !super::offers::compatible(value)
                        && !matches!(
                            raw,
                            "getValue"
                                | "setValue"
                                | "addValueChangeListener"
                                | "removeValueChangeListener"
                                | "deleteValue"
                                | "listValues"
                                | "getValues"
                                | "setValues"
                                | "deleteValues"
                                | "addStyle"
                                | "addElement"
                                | "getResourceText"
                                | "getResourceURL"
                                | "getResourceUrl"
                                | "info"
                                | "log"
                        )
                    {
                        self.blocked
                            .push(format!("未开放的能力 {}", clean(value, 52)));
                    }
                    self.grants.push(clean(value, 72));
                }
                "resource" => {
                    let (name, source) = value.split_once(char::is_whitespace).unwrap_or(("", ""));
                    let source = source.trim();
                    if name.is_empty()
                        || name.len() > 64
                        || !name
                            .bytes()
                            .all(|v| v.is_ascii_alphanumeric() || b"_-.".contains(&v))
                        || !resources.insert(name)
                        || resources.len() > 16
                        || ![
                            "data:text/plain,",
                            "data:text/css,",
                            "data:text/plain;charset=utf-8,",
                        ]
                        .iter()
                        .any(|prefix| source.starts_with(*prefix))
                        || source.len() > 8192
                        || source.chars().any(char::is_whitespace)
                    {
                        self.blocked
                            .push("资源只接受脚本内嵌的 UTF-8 纯文本或 CSS".into());
                    }
                }
                "connect" if value == "self" => {}
                "require" | "connect" | "inject-into" | "sandbox" => {
                    self.blocked.push(format!("未开放 @{key}"))
                }
                _ => {}
            }
        }
        if no_grants && !self.grants.is_empty() {
            self.blocked.push("无附加权限与其他授权声明同时出现".into());
        }
        Ok(())
    }
}

fn script_identity(js: &str) -> (Option<&str>, Option<&str>) {
    let header = js
        .trim_start_matches('\u{feff}')
        .trim_start()
        .strip_prefix("// ==UserScript==")
        .and_then(|body| body.split_once("// ==/UserScript==").map(|v| v.0))
        .unwrap_or("");
    let lookup = |tag: &str| {
        header.lines().find_map(|line| {
            let (key, value) = line
                .trim()
                .strip_prefix("//")?
                .trim()
                .split_once(char::is_whitespace)?;
            (key == tag).then_some(value.trim())
        })
    };
    (
        lookup("@namespace"),
        lookup("@name").or_else(|| lookup("@name:zh-CN")),
    )
}

fn manifest_version(value: &str) -> Option<[u16; 4]> {
    let mut version = [0; 4];
    for (index, part) in value.split('.').enumerate() {
        if part.is_empty()
            || !part.bytes().all(|v| v.is_ascii_digit())
            || (part.len() > 1 && part.starts_with('0'))
        {
            return None;
        }
        *version.get_mut(index)? = part.parse().ok()?;
    }
    (version != [0; 4]).then_some(version)
}

pub fn clean(s: &str, max: usize) -> String {
    s.trim()
        .chars()
        .filter(|ch| {
            !ch.is_control() && !matches!(*ch,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
        .take(max)
        .collect()
}
fn valid_pattern(s: &str) -> bool {
    if matches!(s, "*" | "<all_urls>") {
        return true;
    }
    let Some((scheme, tail)) = s.split_once("://") else {
        return false;
    };
    let Some((host, _)) = tail.split_once('/') else {
        return false;
    };
    let host = host.strip_prefix("*.").unwrap_or(host);
    matches!(scheme, "*" | "http" | "https")
        && !host.is_empty()
        && (host == "*"
            || host
                .bytes()
                .all(|v| v.is_ascii_alphanumeric() || b".-:[]".contains(&v)))
}
fn pattern(p: &str, url: &str) -> bool {
    if !valid_pattern(p) {
        return false;
    }
    let Ok(u) = Url::parse(url) else { return false };
    if !matches!(u.scheme(), "http" | "https") {
        return false;
    }
    if matches!(p, "*" | "<all_urls>") {
        return true;
    }
    let Some((scheme, tail)) = p.split_once("://") else {
        return false;
    };
    if scheme != "*" && scheme != u.scheme() {
        return false;
    }
    let Some((host, path)) = tail.split_once('/') else {
        return false;
    };
    let h = u.host_str().unwrap_or("");
    let authority = &u[url::Position::BeforeHost..url::Position::AfterPort];
    if host != "*"
        && !host.eq_ignore_ascii_case(h)
        && !host.eq_ignore_ascii_case(authority)
        && !host
            .strip_prefix("*.")
            .is_some_and(|rule| matches_host(&rule.to_ascii_lowercase(), h))
    {
        return false;
    }
    let actual = &u[url::Position::BeforePath..url::Position::AfterQuery];
    wildcard(path, actual.strip_prefix('/').unwrap_or(actual))
}
fn wildcard(pattern: &str, input: &str) -> bool {
    let (mut p, mut s) = (0, 0);
    let (pattern, input) = (pattern.as_bytes(), input.as_bytes());
    let mut star = None;
    while s < input.len() {
        if p < pattern.len() && pattern[p] == b'*' {
            p += 1;
            star = Some((p, s));
        } else if p < pattern.len() && pattern[p] == input[s] {
            p += 1;
            s += 1;
        } else if let Some((resume, cursor)) = star {
            s = cursor + 1;
            p = resume;
            star = Some((resume, s));
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|b| *b == b'*')
}

// Validate each component *before* any metadata lookup. File extensions do
// not disambiguate Win32 device names. Apply the same rule inside CRX3 so a
// signed image and a local source cannot disagree about the selected asset.
pub(super) fn ordinary_name(part: &str) -> bool {
    if part.is_empty()
        || part.ends_with([' ', '.'])
        || part.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|'])
        || part
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
    {
        return false;
    }
    let stem = part
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "NUL" | "PRN" | "AUX" | "CONIN$" | "CONOUT$"
    ) {
        return false;
    }
    !stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|s| s.chars().count() == 1 && "0123456789¹²³".contains(s))
}
pub(super) fn local_path(input: &str) -> Fallible<PathBuf> {
    let raw = input.trim().trim_matches('"');
    let path = Path::new(raw);
    let bytes = raw.as_bytes();
    if !path.is_absolute()
        || bytes.len() < 4
        || !bytes[0].is_ascii_alphabetic()
        || bytes[1] != b':'
        || bytes[2..].contains(&b':')
        || !matches!(bytes[2], b'\\' | b'/')
        || raw[3..]
            .trim_end_matches(['\\', '/'])
            .split(['\\', '/'])
            .any(|part| !ordinary_name(part))
        || path
            .components()
            .any(|c| c == std::path::Component::ParentDir)
    {
        return Err("仅接收本地绝对路径".into());
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
        let drive = [bytes[0] as u16, 58, 92, 0];
        // SAFETY: The UTF-16 drive name is terminated and remains valid for this call.
        if !matches!(unsafe { GetDriveTypeW(drive.as_ptr()) }, 2 | 3) {
            return Err("请选择本机磁盘文件".into());
        }
        reject_links(path)?;
    }
    Ok(path.to_owned())
}
#[cfg(windows)]
fn reject_links(path: &Path) -> Fallible {
    use std::os::windows::fs::MetadataExt;
    let components = path
        .ancestors()
        .filter(|v| !v.as_os_str().is_empty())
        .collect::<Vec<_>>();
    for part in components.into_iter().rev() {
        let meta = std::fs::symlink_metadata(part).map_err(|_| "无法读取本地路径")?;
        if meta.file_attributes() & 0x400 != 0 {
            return Err("为避免读到其他位置，请选择实际文件".into());
        }
    }
    Ok(())
}
fn bytes(path: &Path, limit: usize) -> Fallible<Vec<u8>> {
    #[cfg(windows)]
    reject_links(path)?;
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };
        options
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .share_mode(FILE_SHARE_READ);
    }
    let file = options.open(path).map_err(|_| "无法读取文件")?;
    if !file
        .metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= limit as u64)
    {
        return Err("文件过大或类型错误".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_NAME_NORMALIZED, GetFinalPathNameByHandleW,
        };
        let mut buf = vec![0u16; 32768];
        // SAFETY: file remains open, and buf is writable for the specified length.
        let count = unsafe {
            GetFinalPathNameByHandleW(
                file.as_raw_handle().cast(),
                buf.as_mut_ptr(),
                buf.len() as u32,
                FILE_NAME_NORMALIZED,
            )
        } as usize;
        if count == 0 || count >= buf.len() {
            return Err("无法核对打开的文件位置".into());
        }
        let actual = String::from_utf16(&buf[..count]).map_err(|_| "本机文件名编码无效")?;
        let expected = path
            .to_str()
            .ok_or("本机文件名编码无效")?
            .replace('/', "\\");
        if !actual
            .strip_prefix(r"\\?\")
            .is_some_and(|v| v.eq_ignore_ascii_case(&expected))
        {
            return Err("所选文件位置已改变，请检查原目录".into());
        }
    }
    let mut out = vec![];
    file.take(limit as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|_| "文件读取中断，请重试")?;
    if out.len() > limit {
        return Err("文件大小超过上限".into());
    }
    Ok(out)
}
fn text(path: &Path, limit: usize) -> Fallible<String> {
    let out = String::from_utf8(bytes(path, limit)?).map_err(|_| "需要 UTF-8 文本文件")?;
    if out.contains('\0') {
        return Err("文件过大或包含二进制内容".into());
    }
    Ok(out.trim_start_matches('\u{feff}').to_owned())
}
pub fn load_filter(path: &str) -> Fallible<Filter> {
    let path = local_path(path)?;
    if !matches!(suffix(&path).as_str(), "txt" | "list" | "hosts") {
        return Err("请选择 TXT、LIST 或 HOSTS 文本规则".into());
    }
    Filter::parse(&text(&path, 256 * 1024)?, "")
}
fn suffix(file: &Path) -> String {
    file.extension()
        .and_then(|v| v.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}
fn paths(list: &Value) -> Fallible<Vec<String>> {
    match list {
        Value::Array(l) if l.len() <= 60 => l
            .iter()
            .map(|it| {
                it.as_str()
                    .map(str::to_owned)
                    .ok_or("清单列表需要文本".into())
            })
            .collect(),
        Value::Null => Ok(vec![]),
        _ => Err("清单列表过长或格式错误".into()),
    }
}
fn asset(root: &Path, name: &str, suffix_expected: &str) -> Fallible<PathBuf> {
    if name.split('/').any(|part| !ordinary_name(part)) {
        return Err("扩展文件名含保留名称或特殊字符".into());
    }
    let name = Path::new(name);
    if name.as_os_str().is_empty()
        || name.as_os_str().len() > 256
        || name.to_string_lossy().contains(':')
        || name
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
        || suffix(name) != suffix_expected
    {
        return Err("清单中的文件不在允许目录内，或类型不符".into());
    }
    let file = root.join(name);
    #[cfg(windows)]
    reject_links(&file)?;
    let canonical = file.canonicalize().map_err(|_| "未找到清单引用的文件")?;
    if !canonical.starts_with(root.canonicalize().map_err(|_| "扩展目录不可访问")?) {
        return Err("清单文件超出目录".into());
    }
    Ok(file)
}
#[derive(Clone, Copy)]
enum Source<'a> {
    Directory(&'a Path),
    Signed(&'a crx::Archive<'a>),
}
impl Source<'_> {
    fn contains(self, name: &str) -> bool {
        match self {
            Self::Directory(root) => asset(root, name, "json").is_ok(),
            Self::Signed(archive) => archive.contains(name),
        }
    }
    fn read(self, name: &str, ext: &str, limit: usize) -> Fallible<String> {
        let name = name.strip_prefix("./").unwrap_or(name);
        if !name.ends_with(&format!(".{ext}")) || name.contains('\\') {
            return Err("清单资源类型或路径不受支持".into());
        }
        match self {
            Self::Directory(root) => text(&asset(root, name, ext)?, limit),
            Self::Signed(archive) => archive.text(name, limit),
        }
    }
    fn image(self, name: &str, limit: usize) -> Fallible<Vec<u8>> {
        if name.len() > 256 || name.split('/').any(|v| !ordinary_name(v)) {
            return Err("图片路径包含特殊名称或越过目录".into());
        }
        let ext = suffix(Path::new(name));
        if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp") {
            return Err("仅读取 PNG、JPEG 和 WebP".into());
        }
        match self {
            Self::Directory(root) => bytes(&asset(root, name, &ext)?, limit),
            Self::Signed(archive) => archive.image(name, limit),
        }
    }
}
fn panel_name(raw: &str) -> Fallible<&str> {
    let name = raw.strip_prefix("./").unwrap_or(raw);
    if name.is_empty()
        || name.len() > 192
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b" _-./".contains(&c))
        || name
            .split('/')
            .any(|v| v.is_empty() || v.ends_with([' ', '.']) || v.trim() != v)
    {
        return Err("扩展面板仅支持包内相对路径，不能引用外部资源".into());
    }
    Ok(name)
}
// Collect a bounded superset of quoted script/stylesheet references. HTML is
// parsed again inside an isolated frame. Missing resources are never fetched.
fn panel_files(html: &str) -> Fallible<BTreeSet<String>> {
    let mut assets = BTreeSet::new();
    for tag in html.split('<').skip(1) {
        let Some((tag, _)) = tag.split_once('>') else {
            continue;
        };
        let Some((name, attributes)) = tag.split_once(char::is_whitespace) else {
            continue;
        };
        let (wanted, suffix) = if name.eq_ignore_ascii_case("script") {
            ("src", ".js")
        } else if name.eq_ignore_ascii_case("link") {
            ("href", ".css")
        } else {
            continue;
        };
        let mut rest = attributes.trim();
        while !rest.is_empty() {
            let pos = rest
                .find(|c: char| c == '=' || c.is_whitespace())
                .unwrap_or(rest.len());
            let (key, tail) = rest.split_at(pos);
            rest = tail.trim_start();
            let Some(tail) = rest.strip_prefix('=') else {
                continue;
            };
            let tail = tail.trim_start();
            let Some(quote @ ('\'' | '"')) = tail.chars().next() else {
                if key.eq_ignore_ascii_case(wanted) {
                    return Err("扩展面板的脚本或样式路径需用引号标明".into());
                }
                rest = tail
                    .split_once(char::is_whitespace)
                    .map_or("", |v| v.1.trim_start());
                continue;
            };
            let (value, next) = tail[1..]
                .split_once(quote)
                .ok_or("扩展面板资源路径缺少结束引号")?;
            rest = next.trim_start();
            if key.eq_ignore_ascii_case(wanted) && value.ends_with(suffix) {
                assets.insert(panel_name(value)?.to_owned());
                if assets.len() > 24 {
                    return Err("扩展面板资源过多，最多 24 项".into());
                }
            }
        }
    }
    Ok(assets)
}
fn panel(source: Source<'_>, name: &str, budget: &mut usize) -> Fallible<AddonPanel> {
    let name = panel_name(name)?;
    let html = source.read(
        name,
        if name.ends_with(".htm") {
            "htm"
        } else {
            "html"
        },
        (*budget).min(96 * 1024),
    )?;
    *budget -= html.len();
    let mut files = BTreeMap::new();
    let prefix = name.rsplit_once('/').map_or("", |v| v.0);
    for key in panel_files(&html)? {
        let asset = if prefix.is_empty() {
            key.clone()
        } else {
            format!("{prefix}/{key}")
        };
        let text = source.read(
            &asset,
            if key.ends_with(".js") { "js" } else { "css" },
            (*budget).min(MAX_JS),
        )?;
        *budget -= text.len();
        files.insert(key, text);
    }
    Ok(AddonPanel { html, files })
}

// Static, block-only DNR subset. Never broaden an unknown condition to the
// whole domain. A different action, resource type or matcher rejects the set.
fn network_rules(source: Source<'_>, declaration: &Value) -> Fallible<Vec<String>> {
    let unsupported = "仅支持按请求域名阻止子资源的静态规则";
    let records = declaration["rule_resources"]
        .as_array()
        .ok_or(unsupported)?;
    if records.is_empty()
        || records.len() > 8
        || declaration.as_object().is_none_or(|o| o.len() != 1)
    {
        return Err(unsupported.into());
    }
    let mut entries = BTreeSet::new();
    let mut names = BTreeSet::new();
    let mut remaining = 128 * 1024;
    let mut count = 0;
    for record in records {
        let id = record["id"].as_str().ok_or(unsupported)?;
        if id.is_empty()
            || id.starts_with('_')
            || id.len() > 64
            || id.chars().any(char::is_control)
            || !names.insert(id)
            || record["enabled"] != true
            || record.as_object().is_none_or(|o| o.len() != 3)
        {
            return Err(unsupported.into());
        }
        let path = panel_name(record["path"].as_str().ok_or(unsupported)?)?;
        let content = source.read(path, "json", remaining)?;
        remaining -= content.len();
        let data: Value = serde_json::from_str(&content).map_err(|_| "网络规则 JSON 无效")?;
        let mut ids = BTreeSet::new();
        for rule in data.as_array().ok_or(unsupported)? {
            count += 1;
            let row = rule.as_object().ok_or(unsupported)?;
            let id = rule["id"].as_u64().ok_or(unsupported)?;
            if count > 512
                || id == 0
                || id > i32::MAX as u64
                || !ids.insert(id)
                || row
                    .keys()
                    .any(|k| !matches!(k.as_str(), "id" | "priority" | "condition" | "action"))
                || row
                    .get("priority")
                    .is_some_and(|v| v.as_u64().is_none_or(|n| n == 0 || n > i32::MAX as u64))
                || rule["action"].as_object().is_none_or(|v| v.len() != 1)
                || rule["action"]["type"] != "block"
            {
                return Err(unsupported.into());
            }
            let condition = rule["condition"].as_object().ok_or(unsupported)?;
            if condition.len() != 1 {
                return Err(unsupported.into());
            }
            let hosts = if let Some(v) = condition.get("requestDomains") {
                let list = v.as_array().ok_or(unsupported)?;
                if list.is_empty() || list.len() > 128 {
                    return Err(unsupported.into());
                }
                list.iter()
                    .map(|v| v.as_str().ok_or(unsupported))
                    .collect::<Result<Vec<_>, _>>()?
            } else if let Some(v) = condition.get("urlFilter").and_then(Value::as_str) {
                vec![
                    v.strip_prefix("||")
                        .and_then(|v| v.strip_suffix('^'))
                        .ok_or(unsupported)?,
                ]
            } else {
                return Err(unsupported.into());
            };
            for value in hosts {
                let name = domain(value)?;
                if !name.eq_ignore_ascii_case(value) {
                    return Err(unsupported.into());
                }
                entries.insert(name);
                if entries.len() > 128 {
                    return Err("静态阻止列表超过 128 个域名".into());
                }
            }
        }
    }
    if entries.is_empty() {
        return Err("未找到可用的静态阻止规则".into());
    }
    Ok(entries.into_iter().collect())
}
pub(super) enum Selection {
    Package(Box<Bundle>),
    Theme(Box<theme::Offer>),
}
fn manifest(source: Source<'_>) -> Fallible<Selection> {
    let json: Value = serde_json::from_str(&source.read("manifest.json", "json", 96 * 1024)?)
        .map_err(|_| "manifest.json 格式错误")?;
    let name = json["name"].as_str().ok_or("清单缺少名称")?;
    let mut b = Bundle::new(Kind::Manifest, name);
    b.source = if let Source::Signed(archive) = source {
        b.signature = Some(archive.signature.clone());
        "本机 CRX3 签名包"
    } else {
        "本机解包目录"
    }
    .into();
    let version = json["version"].as_str().ok_or("清单缺少版本号")?;
    if manifest_version(version).is_none() {
        return Err("请核对清单版本号，需为一至四段数字".into());
    }
    b.version = version.to_owned();
    if !json["key"].is_null()
        && !json["key"].as_str().is_some_and(|v| {
            !v.is_empty()
                && v.len() <= 4096
                && v.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b))
        })
    {
        return Err("扩展清单中的 key 格式错误".into());
    }
    if let (Some(key), Some(sig)) = (json["key"].as_str(), &b.signature) {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        let key = STANDARD
            .decode(key)
            .map_err(|_| "扩展清单中的公钥格式错误")?;
        if digest(&key) != sig.developer_hash {
            return Err("清单公钥与 CRX3 开发者签名不一致".into());
        }
    }
    b.description = clean(json["description"].as_str().unwrap_or(""), 200);
    localize(source, &json, &mut b)?;
    if !json["theme"].is_null() {
        return theme::offer(b, &json, |name, limit| source.image(name, limit))
            .map(Box::new)
            .map(Selection::Theme);
    }
    if json["manifest_version"].as_u64() != Some(3) {
        b.blocked.push("仅识别 MV3 内容脚本".into())
    }
    for (key, label) in [
        ("host_permissions", "主机权限"),
        ("permissions_optional", "可选授权"),
        ("optional_permissions", "可选授权"),
        ("optional_host_permissions", "可选主机权限"),
        ("chrome_url_overrides", "浏览器页面替换"),
        ("externally_connectable", "外部连接"),
        ("web_accessible_resources", "向网页开放扩展资源"),
        ("commands", "浏览器快捷键"),
        ("omnibox", "地址栏接口"),
        ("devtools_page", "开发者工具页面"),
        ("side_panel", "扩展侧栏"),
        ("sandbox", "扩展专用沙箱页"),
        ("oauth2", "扩展身份授权"),
        ("file_browser_handlers", "文件处理"),
        ("file_handlers", "文件关联"),
    ] {
        if !json[key].is_null() {
            b.blocked.push(label.into())
        }
    }
    for value in paths(&json["permissions"])? {
        if value != "storage" && value != "declarativeNetRequest" {
            b.blocked.push(format!("未开放 {}", clean(&value, 44)))
        }
        b.grants.push(value);
    }
    if b.grants.iter().any(|s| s == "declarativeNetRequest") {
        match network_rules(source, &json["declarative_net_request"]) {
            Ok(hosts) => b.network = hosts,
            Err(reason) => b.blocked.push(reason),
        }
    } else if !json["declarative_net_request"].is_null() {
        b.blocked.push("未声明所需的网络规则权限".into())
    }
    let mut addon = Addon::default();
    let mut budget = MAX_ADDON;
    if !json["action"].is_null() {
        if let Some(popup) = json["action"]["default_popup"]
            .as_str()
            .filter(|v| !v.is_empty())
        {
            addon.popup = Some(panel(source, popup, &mut budget)?);
        } else {
            b.blocked.push("需原生工具栏点击处理程序".into());
        }
    }
    if !json["options_page"].is_null() || !json["options_ui"].is_null() {
        if !json["options_page"].is_null() && !json["options_ui"].is_null() {
            return Err("扩展只能声明一处选项页".into());
        }
        let page = json["options_page"]
            .as_str()
            .or_else(|| json["options_ui"]["page"].as_str())
            .ok_or("扩展选项页路径无效")?;
        addon.options = Some(panel(source, page, &mut budget)?);
    }
    if !json["background"].is_null() {
        let worker = &json["background"]["service_worker"];
        let kind = &json["background"]["type"];
        if (addon.options.is_some() || addon.popup.is_some())
            && (kind.is_null() || kind == "classic")
            && let Some(path) = worker.as_str()
        {
            addon.worker = Some(source.read(panel_name(path)?, "js", budget.min(MAX_JS))?);
        } else {
            b.blocked
                .push("常驻后台、模块工作器或缺少可见的配套面板".into())
        }
    }
    if addon.options.is_some() || addon.popup.is_some() {
        b.addon = Some(addon)
    }
    content_scripts(source, json, b)
}

fn localize(source: Source<'_>, json: &Value, b: &mut Bundle) -> Fallible {
    let name = json["name"].as_str().ok_or("清单缺少名称")?;
    if let Some(lang) = json["default_locale"].as_str() {
        if lang.len() > 24 || !lang.bytes().all(|v| v.is_ascii_alphanumeric() || v == b'_') {
            return Err("默认语言格式错误".into());
        }
        let mut selected = None;
        for code in ["zh_CN", "zh", lang] {
            let name = format!("_locales/{code}/messages.json");
            if source.contains(&name) {
                selected = Some(name);
                break;
            }
        }
        let locale = selected.ok_or("找不到扩展的语言文件")?;
        let messages: Value = serde_json::from_str(&source.read(&locale, "json", 32 * 1024)?)
            .map_err(|_| "语言文件格式错误")?;
        for (key, message) in messages.as_object().ok_or("语言资源缺少文本")? {
            if let Some(value) = message["message"].as_str() {
                let mut value = value.to_owned();
                if let Some(fields) = message["placeholders"].as_object() {
                    for (name, spec) in fields {
                        let content = spec["content"].as_str().ok_or("本地化占位符格式错误")?;
                        if name.len() > 64
                            || name.is_empty()
                            || !name.bytes().all(|v| v.is_ascii_alphanumeric() || v == b'_')
                            || content.len() != 2
                            || !content.starts_with('$')
                            || !(b'1'..=b'9').contains(&content.as_bytes()[1])
                        {
                            return Err("扩展语言文件包含不支持的占位形式".into());
                        }
                        for form in [
                            name.clone(),
                            name.to_ascii_uppercase(),
                            name.to_ascii_lowercase(),
                        ] {
                            value = value.replace(&format!("${form}$"), content);
                        }
                    }
                }
                b.messages.insert(key.clone(), value);
            }
        }
        if let Some(key) = name
            .strip_prefix("__MSG_")
            .and_then(|v| v.strip_suffix("__"))
        {
            b.title = clean(b.messages.get(key).ok_or("未找到本地化名称")?, 72);
        }
    }
    if b.title.is_empty() {
        return Err("请核对主题或扩展名称".into());
    }
    Ok(())
}
fn content_scripts(source: Source<'_>, json: Value, mut b: Bundle) -> Fallible<Selection> {
    let blocks = json["content_scripts"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    if (blocks.is_empty() && b.addon.is_none() && b.network.is_empty()) || blocks.len() > 8 {
        b.blocked.push("需一至八组匹配范围一致的内容脚本".into())
    }
    let mut assets = 0usize;
    for (i, block) in blocks.iter().take(8).enumerate() {
        let matches = paths(&block["matches"])?;
        let excluded = paths(&block["exclude_matches"])?;
        if matches.is_empty() {
            return Err("内容脚本没有指定匹配范围".into());
        }
        for k in [
            "all_frames",
            "match_about_blank",
            "match_origin_as_fallback",
        ] {
            if !block[k].is_null() && block[k].as_bool() != Some(false) {
                b.blocked.push("跨框架执行".into())
            }
        }
        for k in ["include_globs", "exclude_globs"] {
            if !block[k].is_null() {
                b.blocked.push(k.into())
            }
        }
        if !block["world"].is_null() && block["world"].as_str() != Some("ISOLATED") {
            b.blocked.push("主页面执行环境".into())
        }
        let timing = if block["run_at"].is_null() {
            "document_idle"
        } else {
            block["run_at"].as_str().ok_or("清单执行时机错误")?
        }
        .replace('_', "-");
        if i == 0 {
            b.matches = matches;
            b.excluded = excluded;
            b.timing = timing;
        } else if matches != b.matches || excluded != b.excluded || timing != b.timing {
            // A union would let code from one row run on another row's pages.
            b.blocked.push("不同范围或时机的脚本不能合并授权".into());
            continue;
        }
        let scripts = paths(&block["js"])?;
        let styles = paths(&block["css"])?;
        assets += scripts.len() + styles.len();
        if assets > 96 || (scripts.is_empty() && styles.is_empty()) {
            return Err("每组至少需要一个文件，合计最多 96 个".into());
        }
        for name in scripts {
            let code = source.read(&name, "js", MAX_JS.saturating_sub(b.js.len()))?;
            b.js.push_str(&code);
            b.js.push_str("\n;\n");
        }
        for name in styles {
            let style = source.read(&name, "css", MAX_CSS.saturating_sub(b.css.len()))?;
            b.css.push_str(&style);
            b.css.push('\n');
        }
    }
    b.manifest = Some(json);
    b.finish().map(Box::new).map(Selection::Package)
}
#[cfg(test)]
pub fn import(path: &str, extension: bool) -> Fallible<Bundle> {
    match select(path, extension)? {
        Selection::Package(data) => Ok(*data),
        Selection::Theme(_) => Err("主题只能进入外观预览".into()),
    }
}
pub(super) fn select(path: &str, extension: bool) -> Fallible<Selection> {
    let mut path = local_path(path)?;
    if extension && path.is_dir() {
        path.push("manifest.json")
    }
    if extension && suffix(&path) == "crx" {
        let image = bytes(&path, crx::MAX_IMAGE)?;
        let archive = crx::Archive::open(&image)?;
        return manifest(Source::Signed(&archive));
    }
    if extension && path.file_name().is_some_and(|n| n == "manifest.json") {
        return manifest(Source::Directory(
            path.parent().ok_or("请选择解包目录下的 manifest.json")?,
        ));
    }
    if extension || !matches!(suffix(&path).as_str(), "js" | "css") {
        return Err("请选择 JS、CSS 文件或扩展清单".into());
    }
    let style = suffix(&path) == "css";
    let value = text(&path, if style { MAX_CSS } else { MAX_JS })?;
    let mut b = Bundle::inline(
        path.file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("用户脚本"),
        &value,
        style,
    )?;
    b.source = if style { "本机 CSS" } else { "本机 JS" }.into();
    b.finish().map(Box::new).map(Selection::Package)
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Installed {
    pub id: Id,
    #[serde(default)]
    pub generation: u64,
    pub active: Bundle,
    pub previous: Option<Bundle>,
    pub grants: BTreeMap<String, Consent>,
    pub store: BTreeMap<String, Value>,
    #[serde(default)]
    pub previous_store: BTreeMap<String, Value>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Consent {
    // Original records used one timestamp. Upgrade on the first edit, keeping
    // the old deadlines so enabling CSS can never extend executable access.
    #[serde(default)]
    script_expiry: u64,
    #[serde(default)]
    style_expiry: u64,
    #[serde(default)]
    pub network_expiry: u64,
    pub script: bool,
    pub style: bool,
    pub until: u64,
}
impl Consent {
    pub fn expiry(&self, script: bool) -> u64 {
        match (script, self.script, self.style) {
            (true, true, _) => {
                if self.script_expiry == 0 {
                    self.until
                } else {
                    self.script_expiry
                }
            }
            (false, _, true) => {
                if self.style_expiry == 0 {
                    self.until
                } else {
                    self.style_expiry
                }
            }
            _ => 0,
        }
    }
    pub fn grant(&mut self, script: bool, expiry: u64) {
        self.script_expiry = self.expiry(true);
        self.style_expiry = self.expiry(false);
        if script {
            self.script_expiry = expiry
        } else {
            self.style_expiry = expiry
        }
        self.script = self.script_expiry != 0;
        self.style = self.style_expiry != 0;
        self.until = self
            .script_expiry
            .max(self.style_expiry)
            .max(self.network_expiry);
    }
    pub fn network(&mut self, until: u64) {
        self.script_expiry = self.expiry(true);
        self.style_expiry = self.expiry(false);
        self.network_expiry = until;
        self.until = self.script_expiry.max(self.style_expiry).max(until);
    }
    pub fn describe(&self, now: u64) -> String {
        let mut labels = [(true, "代码"), (false, "样式")]
            .into_iter()
            .filter_map(|(script, name)| {
                let left = self.expiry(script).saturating_sub(now);
                (left > 0).then(|| format!("{name}剩余约 {} 天", left.div_ceil(86400000)))
            })
            .collect::<Vec<_>>();
        if self.network_expiry > now {
            labels.push(format!(
                "拦截剩余约 {} 天",
                (self.network_expiry - now).div_ceil(86400000)
            ));
        }
        if labels.is_empty() {
            "授权已过期".into()
        } else {
            labels.join(" · ")
        }
    }
}
pub fn origin_key(origin: &str) -> [u8; 32] {
    Sha256::digest(origin.as_bytes()).into()
}
impl Installed {
    /// Revoking a grant or emptying the store also invalidates in-flight
    /// writes that started with an empty store, including one-shot executions.
    pub fn storage_key(&self, origin: &str) -> String {
        let grant = self.grants.get(origin).map_or(0, |g| g.expiry(true));
        let value = self
            .store
            .get(origin)
            .map_or_else(String::new, Value::to_string);
        format!("{}-{grant}-{}", self.generation, digest(value.as_bytes()))
    }
    pub fn cancel_writes(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }
    pub fn version(&self) -> &str {
        &self.active.version
    }
    pub fn may_run(&self, url: &str, script: bool, time: u64) -> bool {
        let Some(origin) = origin(url) else {
            return false;
        };
        self.active.blocked.is_empty()
            && self.active.matches_url(url)
            && self
                .grants
                .get(&origin)
                .is_some_and(|grant| grant.expiry(script) > time)
    }
    pub fn replace(&mut self, next: Bundle) -> Fallible {
        next.can_replace(&self.active)?;
        if !next.verify() || !self.active.verify() {
            return Err("内容校验失败，已保留原项目".into());
        }
        self.cancel_writes();
        self.previous = Some(std::mem::replace(&mut self.active, next));
        self.previous_store = std::mem::take(&mut self.store);
        self.grants.clear();
        Ok(())
    }
    pub fn rollback(&mut self) -> Fallible {
        let previous = self.previous.as_mut().ok_or("无可用版本")?;
        std::mem::swap(&mut self.active, previous);
        std::mem::swap(&mut self.store, &mut self.previous_store);
        self.grants.clear();
        self.cancel_writes();
        Ok(())
    }
}

#[cfg(test)]
mod probe_tests {
    use super::*;
    #[test]
    fn site_and_destination_exceptions_win_over_extensions() {
        let f = Filter::parse(
            "||ads.example.org^ @@||safe.ads.example.org^",
            "docs.example.org",
        )
        .unwrap();
        let pack = vec!["ads.example.org".to_string()];
        let sim = |from: &str, to: &str| f.explain(from, to, &[&pack]).unwrap();
        assert!(sim("www.example.org", "a.ads.example.org").contains("拦截 · 域名规则"));
        assert!(sim("docs.example.org", "a.ads.example.org").contains("网站例外"));
        assert!(sim("www.example.org", "safe.ads.example.org").contains("资源例外"));
        assert!(sim("www.example.org", "badads.example.org").contains("无匹配"));
        assert!(
            f.explain("www.example.org", "https://example.org/private", &[])
                .is_err()
        );
    }
}
