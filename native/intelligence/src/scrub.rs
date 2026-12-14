//! Conservative filters for derived labels and handoff fields. Selected text
//! is not silently rewritten; it is shown to the user before a model request.
use regex::{Captures, Regex};
use std::sync::LazyLock;
use url::Url;

static LINKS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)https?://[^\s<>"'，。；、）】]+"#).unwrap());
static HEADERS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)(?:authorization|set-cookie|cookie)["']?\s*[=:：][^\r\n]+"#).unwrap()
});
static SECRETS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)(?:(?:bearer|basic)\s+[\w.+/=:-]+|(?:(?-u:\b)(?:api[_-]?key|token|password|access[_-]?token|refresh[_-]?token|client[_-]?secret|authorization|cookie|session|auth|secret|key)|密码|密钥|令牌|验证码)["']?\s*[=:：]\s*(?:"[^"]*"|'[^']*'|[^\s;,，。]+)|(?-u:\b)(?:sk|ghp|gho|ghu|ghs|ghr)[-_][a-z0-9_-]{8,}|eyJ[a-zA-Z0-9_-]{10,}\.[\w-]+\.[\w-]+)"#).unwrap()
});
static PRIVATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)(?:(?-u:\b)[a-z]:[\\/]|\\\\|file:/{1,3}|/(?:home|users|private|mnt)/)[^\r\n\t，；]+|[\w.+-]+@[\w.-]+\.\w+|(?:[0-9]{1,3}\.){3}[0-9]{1,3}(?::\d+)?|(?:localhost|\[::1\])(?::\d+)?"#).unwrap()
});

pub fn source_url(input: &str) -> Option<String> {
    if input.len() > 4096 || input.contains(char::is_control) {
        return None;
    }
    let mut url = Url::parse(input).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    url.set_query(None);
    url.set_fragment(None);
    if SECRETS.is_match(url.path())
        || url.path_segments()?.any(|s| {
            s.len() > 96
                || matches!(
                    s.to_ascii_lowercase().as_str(),
                    "token" | "apikey" | "auth" | "password" | "session" | "secret" | "login"
                )
        })
    {
        url.set_path("/");
    }
    Some(url.into())
}

pub fn label(input: &str, limit: usize) -> String {
    let bounded = input
        .chars()
        .take(8192)
        .filter(|c| {
            !c.is_control() && !matches!(*c,'\u{202A}'..='\u{202E}'|'\u{2066}'..='\u{2069}')
        })
        .collect::<String>();
    let clean = LINKS.replace_all(&bounded, |cap: &Captures<'_>| {
        source_url(&cap[0]).unwrap_or_else(|| "［私密链接］".into())
    });
    let clean = HEADERS.replace_all(&clean, "［已隐藏］");
    SECRETS
        .replace_all(&clean, "［已隐藏］")
        .chars()
        .take(limit)
        .collect::<String>()
        .trim()
        .to_string()
}

pub fn handoff(input: &str) -> String {
    if input.to_uppercase().contains("PRIVATE KEY-----") {
        return "［已脱敏］".into();
    }
    let clean = label(input, 512);
    let safe = LINKS.replace_all(&clean, |cap: &Captures<'_>| {
        let Ok(url) = Url::parse(&cap[0]) else {
            return "［私密链接］".into();
        };
        match url.domain() {
            Some(host)
                if url.scheme() == "https"
                    && host.contains('.')
                    && ![
                        "local",
                        "localhost",
                        "corp",
                        "private",
                        "lan",
                        "home",
                        "internal",
                    ]
                    .contains(&host.trim_end_matches('.').rsplit('.').next().unwrap_or("")) =>
            {
                format!("https://{host}")
            }
            _ => "［本地链接］".into(),
        }
    });
    PRIVATE.replace_all(&safe, "［已脱敏］").into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn redact() {
        assert_eq!(
            source_url("https://test.invalid/a?q=private#hash").unwrap(),
            "https://test.invalid/a"
        );
        assert!(source_url("https://user:pass@bad.test").is_none());
        assert_eq!(
            label("m https://doc.test/?info=yes#h", 100),
            "m https://doc.test/"
        );
        let s = handoff(
            r"测试 https://test.invalid/private/?key=never https://127.0.0.1:1234/?session=never Bearer something-secret x@y.z C:\Projects\Private\docs",
        );
        for v in [
            "127.0.0.1",
            "never",
            "private",
            "something-secret",
            "@",
            "Private",
        ] {
            assert!(!s.contains(v), "{s}");
        }
    }
}
