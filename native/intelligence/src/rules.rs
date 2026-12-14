//! Pure rule planning. The browser owns site permissions, page identity,
//! asynchronous dispatch, and the association between a book and one
//! workspace + environment. Those grants never appear in the interchange.
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::sync::LazyLock;
use url::{Host, Url};

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Zoom,
    Reader,
    Translate,
    Pin,
    Font,
    Hide,
    Volume,
    Rate,
    Script,
    Idle,
    Fullscreen,
    Route,
    Folder,
    Completed,
    Workspace,
    Size,
    External,
    Monitor,
    Chain,
    Schedule,
}
impl Kind {
    pub const ALL: [Kind; 20] = [
        Self::Zoom,
        Self::Pin,
        Self::Reader,
        Self::Translate,
        Self::Font,
        Self::Size,
        Self::Hide,
        Self::Volume,
        Self::Rate,
        Self::Idle,
        Self::Folder,
        Self::Completed,
        Self::Workspace,
        Self::Script,
        Self::Fullscreen,
        Self::External,
        Self::Route,
        Self::Monitor,
        Self::Schedule,
        Self::Chain,
    ];
    pub fn title(self) -> &'static str {
        match self {
            Self::Zoom => "网页缩放",
            Self::Pin => "固定标签",
            Self::Reader => "阅读正文",
            Self::Translate => "翻译",
            Self::Font => "网页字体",
            Self::Size => "网页字号",
            Self::Hide => "隐藏元素",
            Self::Volume => "媒体音量",
            Self::Rate => "播放速度",
            Self::Idle => "闲置休眠",
            Self::Folder => "下载目录",
            Self::Completed => "下载完成",
            Self::Workspace => "工作区布局",
            Self::Script => "脚本范围",
            Self::Fullscreen => "视频全屏",
            Self::External => "外链分流",
            Self::Route => "网站线路",
            Self::Monitor => "变化监控",
            Self::Schedule => "定时检查",
            Self::Chain => "命令链",
        }
    }
    pub fn hint(self) -> &'static str {
        match self {
            Self::Zoom => "缩放百分比，30 到 300",
            Self::Volume => "音量百分比，0 到 100",
            Self::Rate => "播放倍速，0.25 到 4",
            Self::Idle => "闲置分钟，1 到 10080",
            Self::Folder => "已有本地磁盘目录",
            Self::Completed => "notify 通知或 reveal 提示定位",
            Self::Workspace => "当前可用的布局名",
            Self::Script => "已安装脚本的标识",
            Self::Font => "一个本地字体名",
            Self::Size => "字号，10 到 48",
            Self::Hide => "类名或 ID，例如 .banner 或 #promo",
            Self::External => "目标工作区名字",
            Self::Route => "线路名或代理组，分流前先核对",
            Self::Monitor | Self::Schedule => "间隔分钟，5 到 43200",
            Self::Chain => "已保存的命令链名",
            _ => "不需要填写动作值",
        }
    }
    pub fn seed(self) -> &'static str {
        match self {
            Self::Zoom => "110",
            Self::Volume => "50",
            Self::Rate => "1.5",
            Self::Idle => "30",
            Self::Size => "18",
            Self::Font => "Microsoft YaHei",
            Self::Completed => "notify",
            Self::Monitor | Self::Schedule => "1440",
            _ => "",
        }
    }
    pub fn needs_confirmation(self) -> bool {
        matches!(
            self,
            Self::Translate
                | Self::Script
                | Self::Fullscreen
                | Self::External
                | Self::Route
                | Self::Chain
                | Self::Monitor
                | Self::Schedule
        )
    }
    pub fn multiple(self) -> bool {
        matches!(self, Self::Script | Self::Hide | Self::Chain)
    }
    pub fn has_value(self) -> bool {
        !matches!(
            self,
            Self::Reader | Self::Translate | Self::Pin | Self::Fullscreen
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub priority: i32,
    pub enabled: bool,
    pub kind: Kind,
    #[serde(rename = "match")]
    pub pattern: String,
    pub value: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Book {
    version: u8,
    paused: bool,
    items: Vec<Rule>,
}

static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new("^[A-Za-z0-9_-]{1,72}$").unwrap());
static SELECTOR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(?:[a-z][a-z0-9-]*)?(?:[#.][a-z0-9_-]+)+$").unwrap());
static HOST: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$").unwrap());
fn no_private_data(s: &str) -> bool {
    !s.chars().any(char::is_control)
        && !s.contains("://")
        && !s.contains(['?', '#', '@'])
        && ![
            "password",
            "authorization",
            "cookie",
            "passwd",
            "bearer ",
            "token=",
            "apikey",
            "secret",
            "sk-",
        ]
        .iter()
        .any(|p| s.to_lowercase().contains(p))
}
fn domain(raw: &str) -> Result<String, String> {
    const INVALID: &str = "请输入普通域名，不含协议、端口、账号、路径或查询";
    let raw = raw.trim();
    if raw == "*" {
        return Ok(raw.into());
    }
    let (host, wild) = if let Some(h) = raw.strip_prefix("*.") {
        (h, true)
    } else {
        (raw, false)
    };
    if host.is_empty()
        || host.contains([':', '/', '\\', '@', '%', '?', '#', '*'])
        || host.contains(char::is_whitespace)
    {
        return Err(INVALID.into());
    }
    let url = Url::parse(&format!("https://{host}/")).map_err(|_| INVALID)?;
    if wild && !matches!(url.host(), Some(Host::Domain(_))) {
        return Err("IP 地址不能使用通配符".into());
    }
    let name = url.host_str().ok_or(INVALID)?.trim_end_matches('.');
    if name.is_empty() || name.len() > 253 || !name.split('.').all(|v| HOST.is_match(v)) {
        return Err(INVALID.into());
    }
    Ok(if wild {
        format!("*.{name}")
    } else {
        name.to_string()
    })
}
fn extensions(value: &str) -> Result<String, String> {
    if value == "*" {
        return Ok(value.into());
    }
    let mut list = BTreeSet::new();
    for p in value
        .split(|ch: char| ch == ',' || ch == '，' || ch.is_whitespace())
        .filter(|v| !v.is_empty())
    {
        let s = p.strip_prefix('.').unwrap_or(p);
        if s.is_empty() || s.len() > 20 || !s.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err("扩展名只可包含字母与数字，例如 zip,7z".into());
        }
        list.insert(s.to_ascii_lowercase());
    }
    if list.is_empty() {
        return Err("需要指定扩展名".into());
    }
    Ok(list.into_iter().collect::<Vec<_>>().join(","))
}
fn valid_folder(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/')
        && !value[2..].contains([':', '*', '?', '"', '<', '>', '|'])
        && !value[3..]
            .split(['\\', '/'])
            .any(|part| part == ".." || part == "." || part.ends_with('.') || part.ends_with(' '))
}
fn matches_host(pattern: &str, site: &str) -> bool {
    if pattern == "*" {
        return !site.is_empty();
    }
    let Some(tail) = pattern.strip_prefix("*.") else {
        return site == pattern;
    };
    tail == site || site.strip_suffix(tail).is_some_and(|s| s.ends_with('.'))
}
impl Rule {
    pub fn validated(mut self) -> Result<Self, String> {
        if !ID.is_match(&self.id)
            || !(-10_000..=10_000).contains(&self.priority)
            || self.name.chars().count() > 64
            || !no_private_data(&self.name)
            || self.pattern.chars().count() > 512
            || self.value.chars().count() > 1024
            || self
                .pattern
                .chars()
                .chain(self.value.chars())
                .any(char::is_control)
        {
            return Err("规则标识、名称、条件或优先级无效".into());
        }
        if self.name.trim().is_empty() {
            self.name = self.kind.title().into()
        }
        self.name = self.name.trim().into();
        let p = self.pattern.trim();
        let v = self.value.trim();
        self.pattern = match self.kind {
            Kind::Folder | Kind::Completed => extensions(p)?,
            Kind::Workspace if !p.is_empty() && no_private_data(p) => p.to_owned(),
            Kind::Workspace => return Err("请指定工作区名".into()),
            _ => domain(p)?,
        };
        let multiple = self.pattern == "*" || self.pattern.starts_with("*.");
        if multiple
            && matches!(
                self.kind,
                Kind::Translate
                    | Kind::Script
                    | Kind::Monitor
                    | Kind::Schedule
                    | Kind::Chain
                    | Kind::Hide
                    | Kind::Font
                    | Kind::Size
                    | Kind::Pin
                    | Kind::External
                    | Kind::Reader
            )
        {
            return Err("此动作需要明确指定单个网站".into());
        }
        let range = |min: f64, max: f64, whole: bool| -> Result<String, String> {
            let n = v.parse::<f64>().map_err(|_| self.kind.hint())?;
            if !n.is_finite() || n < min || n > max || whole && n.fract() != 0. {
                return Err(self.kind.hint().into());
            }
            Ok(n.to_string())
        };
        self.value = match self.kind {
            Kind::Zoom => range(30., 300., true)?,
            Kind::Volume => range(0., 100., true)?,
            Kind::Rate => range(0.25, 4., false)?,
            Kind::Idle => range(1., 10080., true)?,
            Kind::Size => range(10., 48., true)?,
            Kind::Schedule | Kind::Monitor => range(5., 43200., true)?,
            Kind::Font
                if !v.is_empty()
                    && v.chars().count() <= 64
                    && v.chars()
                        .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-')) =>
            {
                v.into()
            }
            Kind::Folder if valid_folder(v) => v.into(),
            Kind::Completed if matches!(v, "notify" | "reveal") => v.into(),
            Kind::Script if ID.is_match(v) => v.into(),
            Kind::Hide if v.len() <= 240 && v.split(',').all(|s| SELECTOR.is_match(s.trim())) => {
                v.split(',').map(str::trim).collect::<Vec<_>>().join(",")
            }
            Kind::Workspace | Kind::Chain | Kind::External
                if !v.is_empty() && v.chars().count() <= 80 && no_private_data(v) =>
            {
                v.into()
            }
            Kind::Route
                if self.pattern != "*"
                    && !v.is_empty()
                    && v != "GLOBAL"
                    && !v.contains(',')
                    && v.len() <= 128
                    && no_private_data(v) =>
            {
                v.into()
            }
            _ if !self.kind.has_value() && v.is_empty() => String::new(),
            _ => return Err(self.kind.hint().into()),
        };
        Ok(self)
    }
    pub fn matches(&self, event: Trigger<'_>) -> bool {
        match (event, self.kind) {
            (Trigger::Download(extension), Kind::Folder | Kind::Completed) => {
                self.pattern == "*"
                    || self
                        .pattern
                        .split(',')
                        .any(|e| e.eq_ignore_ascii_case(extension))
            }
            (Trigger::Workspace(name), Kind::Workspace) => self.pattern == name,
            (Trigger::External(host), Kind::External) => matches_host(&self.pattern, host),
            (_, Kind::Workspace | Kind::Folder | Kind::Completed | Kind::External) => false,
            (Trigger::Page(host), _) => matches_host(&self.pattern, host),
            _ => false,
        }
    }
}
pub fn validate_book(items: &[Rule]) -> Result<Vec<Rule>, String> {
    if items.len() > 256 {
        return Err("每个项目至多保留 256 条规则".into());
    }
    let mut ids = BTreeSet::new();
    items
        .iter()
        .map(|r| {
            if !ids.insert(r.id.as_str()) {
                return Err("存在重复的规则标识".into());
            }
            r.clone().validated()
        })
        .collect()
}
pub fn import(raw: &str) -> Result<Vec<Rule>, String> {
    if raw.len() > 1024 * 1024 {
        return Err("规则文件大于 1 MiB".into());
    }
    let book: Book = serde_json::from_str(raw.trim_start_matches('\u{feff}'))
        .map_err(|_| "请选择规则 JSON 文件")?;
    if !matches!(book.version, 1 | 2) {
        return Err("当前支持 4.0 和 5.0 规则文件".into());
    }
    let mut accepted = validate_book(&book.items)?;
    for rule in &mut accepted {
        rule.enabled = false;
    }
    Ok(accepted)
}
pub fn export(items: &[Rule]) -> Result<String, String> {
    let mut items = validate_book(items)?;
    for r in &mut items {
        r.enabled = false
    }
    serde_json::to_string_pretty(&Book {
        version: 2,
        paused: true,
        items,
    })
    .map_err(|_| "无法编码规则".into())
}
#[derive(Clone, Copy, Debug)]
pub enum Trigger<'a> {
    Page(&'a str),
    External(&'a str),
    Download(&'a str),
    Workspace(&'a str),
}
#[derive(Debug, PartialEq, Eq, Clone)]
pub enum Decision {
    Ready,
    Paused,
    Disabled,
    Manual,
    Conflict(String),
}
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Hit {
    pub index: usize,
    pub decision: Decision,
}
/// Stable order for equal priorities. Private contexts produce neither
/// matches nor logs. Disabled rules cannot shadow an active one.
pub fn trial(items: &[Rule], event: Trigger<'_>, paused: bool, private: bool) -> Vec<Hit> {
    if private {
        return Vec::new();
    }
    let mut hits = items
        .iter()
        .enumerate()
        .filter(|(_, v)| v.matches(event))
        .collect::<Vec<_>>();
    hits.sort_by_key(|(_, v)| std::cmp::Reverse(v.priority));
    let mut assigned = HashMap::<(Kind, &str), String>::new();
    hits.into_iter()
        .map(|(index, v)| {
            let key = (
                v.kind,
                if v.kind.multiple() {
                    v.value.as_str()
                } else {
                    ""
                },
            );
            let decision = if !v.enabled {
                Decision::Disabled
            } else if paused {
                Decision::Paused
            } else if let Some(id) = assigned.get(&key) {
                Decision::Conflict(id.clone())
            } else {
                assigned.insert(key, v.id.clone());
                if v.kind.needs_confirmation() {
                    Decision::Manual
                } else {
                    Decision::Ready
                }
            };
            Hit { index, decision }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rule(id: &str, k: Kind, pattern: &str, value: &str, priority: i32) -> Rule {
        Rule {
            id: id.into(),
            name: String::new(),
            kind: k,
            pattern: pattern.into(),
            value: value.into(),
            priority,
            enabled: true,
        }
    }
    #[test]
    fn deterministic_priority_and_compatibility() {
        let mut items = vec![
            rule("first", Kind::Zoom, "*.example.org", "100", 1),
            rule("a", Kind::Zoom, "a.example.org", "120", 2),
            rule("b", Kind::Zoom, "*", "90", 2),
            rule("c", Kind::Hide, "a.example.org", ".ad", 0),
            rule("d", Kind::Hide, "a.example.org", ".ad", 0),
            rule("e", Kind::Hide, "a.example.org", "#next", 0),
            rule("f", Kind::Translate, "a.example.org", "", 0),
        ];
        items = validate_book(&items).unwrap();
        let event = Trigger::Page("a.example.org");
        let hits = trial(&items, event, false, false);
        assert_eq!(
            hits[0],
            Hit {
                index: 1,
                decision: Decision::Ready
            }
        );
        assert_eq!(hits[1].decision, Decision::Conflict("a".into()));
        assert_eq!(hits[2].decision, Decision::Conflict("a".into()));
        assert_eq!(hits[3].decision, Decision::Ready);
        assert_eq!(hits[4].decision, Decision::Conflict("c".into()));
        assert_eq!(hits[5].decision, Decision::Ready);
        assert_eq!(hits[6].decision, Decision::Manual);
        assert!(trial(&items, event, false, true).is_empty());
        assert!(
            trial(&items, event, true, false)
                .iter()
                .all(|h| h.decision == Decision::Paused)
        );
        items[1].enabled = false;
        assert_eq!(
            trial(&items, event, false, false)[1].decision,
            Decision::Ready
        );
        assert!(items[0].matches(Trigger::Page("example.org")));
        assert!(!items[0].matches(Trigger::Page("badexample.org")));
        assert!(!items[0].matches(Trigger::Download("example.org")));
    }
    #[test]
    fn old_and_new_interchange_does_not_transfer_authority() {
        let legacy = r#"{"version":1,"paused":false,"items":[{"id":"a","match":"*.Example.org","value":"120","kind":"zoom","enabled":true}]}"#;
        let items = import(legacy).unwrap();
        assert!(!items[0].enabled);
        assert_eq!(items[0].pattern, "*.example.org");
        assert_eq!(items, import(&export(&items).unwrap()).unwrap());
        let mut bad = items.clone();
        bad.push(items[0].clone());
        assert!(export(&bad).is_err());
        assert!(import(&legacy.replace("\"id\":", "\"scope\":1,\"id\":")).is_err());
        let folder = rule("b", Kind::Folder, ".ZIP，pdf,Zip", r"C:\Synthetic", 3)
            .validated()
            .unwrap();
        assert_eq!(folder.pattern, "pdf,zip");
        assert!(folder.matches(Trigger::Download("ZIP")));
        assert!(!folder.matches(Trigger::Page("zip")));
        for v in [
            r"\\server\folder",
            r"C:\safe\..\other",
            r"C:\safe:stream",
            "https://example.net",
        ] {
            assert!(rule("x", Kind::Folder, "zip", v, 0).validated().is_err())
        }
    }
    #[test]
    fn malformed_or_overbroad_conditions_are_rejected() {
        for invalid in [
            "user@site",
            "x?token=x",
            "x#y",
            "*.127.0.0.1",
            "bad host",
            "bad\\host",
            "example.org/",
            "a..b",
            "",
        ] {
            assert!(domain(invalid).is_err(), "accepted {invalid}");
        }
        for (k, v) in [
            (Kind::Hide, "*"),
            (Kind::Hide, ".ad{display:none}"),
            (Kind::Rate, "NaN"),
            (Kind::Zoom, "999"),
            (Kind::Pin, "yes"),
            (Kind::Completed, "open"),
            (Kind::Font, "a;"),
            (Kind::Script, "run()"),
        ] {
            assert!(rule("x", k, "site.org", v, 0).validated().is_err());
        }
        assert!(rule("x", Kind::Reader, "*", "", 0).validated().is_err());
    }
}
