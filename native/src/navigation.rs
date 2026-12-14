//! Parsing a draft is local and side effect free. A page can never dispatch a UI command.
use serde::{Deserialize, Serialize};
use url::Url;

pub const HOME: &str = "zhi://newtab";
pub const ENGINES: [(&str, &str); 6] = [
    ("百度", "https://www.baidu.com/s?wd=%s"),
    ("必应", "https://www.bing.com/search?q=%s"),
    ("Google", "https://www.google.com/search?q=%s"),
    ("DuckDuckGo", "https://duckduckgo.com/?q=%s"),
    ("GitHub", "https://github.com/search?q=%s"),
    ("知乎", "https://www.zhihu.com/search?type=content&q=%s"),
];
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Link {
    pub name: String,
    pub url: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Category {
    pub name: String,
    pub links: Vec<Link>,
}

pub fn defaults() -> Vec<Category> {
    serde_json::from_str(include_str!("../assets/home.json")).expect("validated factory defaults")
}
pub fn builtins() -> Vec<Link> {
    [
        ("g", ENGINES[2].1),
        ("gg", ENGINES[2].1),
        ("b", ENGINES[0].1),
        ("bd", ENGINES[0].1),
        ("bi", ENGINES[1].1),
        ("zh", ENGINES[5].1),
        ("gh", ENGINES[4].1),
        ("ghs", ENGINES[4].1),
        ("bl", "https://search.bilibili.com/all?keyword=%s"),
    ]
    .into_iter()
    .map(|(n, u)| Link {
        name: n.into(),
        url: u.into(),
    })
    .collect()
}
pub fn checked_web(s: &str) -> Result<String, String> {
    if s.is_empty() || s.len() > 16384 || s.chars().any(char::is_control) || s.contains('\\') {
        return Err("网址为空、过长或含控制字符".into());
    }
    let url = Url::parse(s).map_err(|_| "请检查网址")?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("仅允许不含身份凭据的 HTTP 或 HTTPS 地址".into());
    }
    Ok(url.to_string())
}
pub fn internal(s: &str) -> Option<&'static str> {
    let key = s.strip_prefix("zhi:")?.trim_matches(['/', '\\']);
    [
        "newtab",
        "blank",
        "all",
        "settings",
        "bookmarks",
        "history",
        "downloads",
        "shortcuts",
        "commands",
        "extensions",
        "themes",
        "notes",
        "tasks",
        "privacy",
        "network",
        "about",
        "performance",
        "tools",
        "library",
        "agents",
        "scripts",
        "ai",
    ]
    .into_iter()
    .find(|v| key.eq_ignore_ascii_case(v))
}
pub fn validate(s: &str) -> Result<String, String> {
    if let Some(key) = internal(s) {
        return Ok(format!("zhi://{key}"));
    }
    checked_web(s)
}
pub fn valid_label(s: &str, limit: usize) -> bool {
    !s.is_empty()
        && s.trim() == s
        && s.chars().count() <= limit
        && !s.chars().any(|c| {
            c.is_control()
                || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{200b}'|'\u{feff}')
        })
}
pub fn reserved_alias(s: &str) -> bool {
    ["bm", "hs", "dl", "all", "st", "th", "kb"]
        .iter()
        .any(|v| s.eq_ignore_ascii_case(v))
}
pub fn valid_entry(l: &Link, engine: bool) -> bool {
    if !valid_label(&l.name, 36)
        || !engine
            && (l.name.chars().any(char::is_whitespace)
                || l.name.contains(['/', ':', '@', '>', '\\'])
                || reserved_alias(&l.name))
    {
        return false;
    }
    let u = &l.url;
    if u.trim() != u || u.len() > 4096 || u.chars().any(char::is_whitespace) {
        return false;
    }
    if !engine && internal(u).is_some() {
        return true;
    }
    let address = if engine || u.contains("%s") {
        if u.matches("%s").count() != 1
            || u.split_once('#')
                .is_some_and(|(_, frag)| frag.contains("%s"))
        {
            return false;
        }
        let Ok(url) = search(u, "预览") else {
            return false;
        };
        url
    } else {
        let Ok(url) = checked_web(u) else {
            return false;
        };
        url
    };
    Url::parse(&address).is_ok_and(|url| {
        !url.query_pairs().any(|(key, _)| {
            matches!(
                key.to_ascii_lowercase().as_str(),
                "key"
                    | "token"
                    | "apikey"
                    | "api_key"
                    | "sig"
                    | "session"
                    | "auth"
                    | "password"
                    | "access_token"
                    | "secret"
                    | "signature"
            )
        })
    })
}
pub fn search(template: &str, q: &str) -> Result<String, String> {
    if q.trim().is_empty() {
        return Err("请输入搜索词".into());
    }
    if !template.contains("%s")
        || template.split_once("://").is_none_or(|(_, rest)| {
            rest.starts_with('/')
                || rest
                    .split(['/', '?', '#'])
                    .next()
                    .unwrap_or("")
                    .contains("%s")
        })
    {
        return Err("搜索模板需要在主机名之后包含 %s".into());
    }
    let escaped: String = url::form_urlencoded::byte_serialize(q.trim().as_bytes()).collect();
    checked_web(&template.replace("%s", &escaped))
}
pub fn classify(raw: &str, engine: &str, aliases: &[Link]) -> Result<String, String> {
    if raw.len() > 16384 || raw.chars().any(char::is_control) {
        return Err("输入过长或含换行、控制字符".into());
    }
    let s = raw.trim();
    if matches!(s, "" | "about:blank") {
        return Ok(HOME.into());
    }
    if s.starts_with("zhi:") {
        return validate(s);
    }
    if s.starts_with('\\')
        || s.starts_with("//")
        || s.get(1..3).is_some_and(|v| v == ":\\" || v == ":/")
    {
        return Err("本地文件请使用文件选择器打开".into());
    }
    if let Some(cmd) = s.strip_prefix('/') {
        let (word, q) = cmd.split_once(char::is_whitespace).unwrap_or((cmd, ""));
        if word.eq_ignore_ascii_case("gh") && q.trim().is_empty() {
            return Ok("https://github.com/".into());
        }
        if let Some((_, page)) = [
            ("bm", "bookmarks"),
            ("hs", "history"),
            ("dl", "downloads"),
            ("all", "all"),
            ("st", "settings"),
            ("th", "themes"),
            ("kb", "shortcuts"),
        ]
        .into_iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(word) && q.trim().is_empty())
        {
            return Ok(format!("zhi://{page}"));
        }
        if let Some(a) = aliases.iter().find(|a| a.name.eq_ignore_ascii_case(word)) {
            if !a.url.contains("%s") {
                if !q.trim().is_empty() {
                    return Err("该快捷词只打开固定地址，不能携带参数".into());
                }
                return validate(&a.url);
            }
            if q.is_empty() {
                return Err("请在快捷词后输入搜索内容".into());
            }
            return search(&a.url, q);
        }
        return Err("未知指令，Ctrl+K 可查找命令".into());
    }
    if let Some((word, q)) = s.split_once(char::is_whitespace) {
        if let Some(a) = aliases
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(word) && a.url.contains("%s"))
        {
            return search(&a.url, q);
        }
        if !s.contains("://") {
            return search(engine, s);
        }
    }
    let head = s.split(['/', '?', '#']).next().unwrap_or("");
    let local = head.starts_with("localhost:")
        || head == "localhost"
        || head.starts_with('[')
        || head
            .split(':')
            .next()
            .is_some_and(|ip| ip.parse::<std::net::IpAddr>().is_ok());
    if s.contains("://") {
        return checked_web(s);
    }
    if head.contains('@') || s.contains('\\') {
        return Err("请检查地址中的身份信息或路径".into());
    }
    if !s.contains(' ')
        && (head.contains('.') || local)
        && !head.starts_with('.')
        && !head.ends_with('.')
    {
        return checked_web(&format!("{}://{s}", if local { "http" } else { "https" }));
    }
    if s.split_once(':').is_some_and(|(p, _)| {
        p.chars()
            .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
    }) {
        return Err("不能使用此协议导航".into());
    }
    search(engine, s)
}
pub fn clean(s: &str) -> String {
    let Ok(u) = Url::parse(s) else {
        return s.into();
    };
    if !matches!(u.scheme(), "http" | "https")
        || u.query_pairs().any(|(k, _)| {
            matches!(
                k.to_lowercase().as_str(),
                "x-amz-signature"
                    | "signature"
                    | "sig"
                    | "x-goog-signature"
                    | "token"
                    | "auth"
                    | "access_token"
            )
        })
    {
        return s.into();
    }
    let (body, frag) = s.split_at(s.find('#').unwrap_or(s.len()));
    let Some((base, query)) = body.split_once('?') else {
        return s.into();
    };
    let parts = query
        .split('&')
        .filter(|s| {
            let key = s.split('=').next().unwrap_or("").to_lowercase();
            !key.starts_with("utm_")
                && !matches!(
                    key.as_str(),
                    "fbclid"
                        | "gclid"
                        | "dclid"
                        | "msclkid"
                        | "mc_cid"
                        | "mc_eid"
                        | "spm"
                        | "igshid"
                        | "twclid"
                )
        })
        .collect::<Vec<_>>();
    format!(
        "{base}{}{frag}",
        if parts.is_empty() {
            String::new()
        } else {
            format!("?{}", parts.join("&"))
        }
    )
}
pub fn public_link(s: &str) -> Option<String> {
    let u = Url::parse(&checked_web(s).ok()?).ok()?;
    if u.query().is_some()
        || u.fragment().is_some()
        || u.path_segments()?
            .any(|p| p.len() > 64 || p.to_ascii_lowercase().contains("token"))
    {
        return None;
    }
    Some(u.into())
}
pub fn host(s: &str) -> String {
    Url::parse(s)
        .ok()
        .and_then(|u| u.host_str().map(String::from))
        .unwrap_or_default()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn defaults_and_aliases() {
        assert_eq!(
            defaults().iter().map(|c| c.links.len()).collect::<Vec<_>>(),
            vec![9; 6]
        );
        for l in defaults().iter().flat_map(|c| c.links.iter()) {
            checked_web(&l.url).unwrap();
        }
        let resolve = |s| classify(s, ENGINES[0].1, &builtins());
        assert_eq!(resolve("gh Rust 中文"), resolve("/ghs Rust 中文"));
        assert!(
            resolve("gh Rust 中文")
                .unwrap()
                .contains("github.com/search?q=Rust+%E4%B8%AD%E6%96%87")
        );
        assert_eq!(resolve("/gh").unwrap(), "https://github.com/");
        assert_eq!(
            resolve("127.0.0.1:8080/hello").unwrap(),
            "http://127.0.0.1:8080/hello"
        );
        for bad in [
            "javascript:alert(1)",
            "file:///abc",
            "https://uid:x@site.com",
            "C:\\temp\\a",
            "zhi://settings?role=admin",
            "/delete",
            "https://a.b\n",
            "data:text/html,x",
        ] {
            assert!(resolve(bad).is_err(), "{bad}")
        }
    }
    #[test]
    fn clean_only_known_params() {
        let signed = "https://example.org/a?utm_source=source&sig=a#b";
        assert_eq!(clean(signed), signed);
        assert_eq!(
            clean("https://a.cn/?a=b&a=%20&fbclid=t#p"),
            "https://a.cn/?a=b&a=%20#p"
        );
        assert!(public_link(signed).is_none());
    }
}
