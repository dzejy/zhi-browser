//! Opt-in input suggestions are a separate network consumer. No credentials,
//! redirects or automatic route discovery. Old responses own no UI state.
use super::*;
use tokio::{sync::oneshot, task::AbortHandle};
const MAX_REPLY: usize = 48 * 1024;
const PAUSE: Duration = Duration::from_millis(350);
type Suggestions = Fallible<Vec<String>>;

pub fn valid_endpoint(s: &str) -> bool {
    if !navigation::valid_entry(
        &navigation::Link {
            name: "建议".to_owned(),
            url: s.to_owned(),
        },
        true,
    ) {
        return false;
    }
    url::Url::parse(s).is_ok_and(|u| {
        u.fragment().is_none()
            && (u.scheme() == "https"
                || cfg!(any(test, feature = "qa"))
                    && u.scheme() == "http"
                    && u.host_str() == Some("127.0.0.1"))
    })
}
fn suitable(raw: &str) -> bool {
    let q = raw.trim();
    if !(2..=64).contains(&q.chars().count())
        || q.chars()
            .any(|c| !(c.is_alphanumeric() || matches!(c, ' ' | '-' | '+' | '，' | '？')))
    {
        return false;
    }
    if q.len() > 48 && q.is_ascii() && !q.contains(' ')
        || q.chars().filter(|c| c.is_ascii_digit()).count() > 4
    {
        return false;
    }
    let folded = q.to_ascii_lowercase();
    ![
        "password",
        "passwd",
        "secret",
        "key ",
        "api-",
        "bearer ",
        "cookie",
        "token",
        "sk-",
        "zhidoc",
        "密码",
        "密钥",
        "验证码",
        "私钥",
        "登录",
        "口令",
    ]
    .into_iter()
    .any(|v| folded.contains(v))
        && !query::Parsed::new(q).local()
}
fn decode(raw: &[u8], q: &str) -> Suggestions {
    if raw.len() > MAX_REPLY {
        return Err("建议内容过长".into());
    }
    let value: serde_json::Value = serde_json::from_slice(raw).map_err(|_| "建议响应格式不兼容")?;
    let list = value
        .as_array()
        .filter(|v| v.first().and_then(|s| s.as_str()) == Some(q))
        .and_then(|v| v.get(1))
        .and_then(|v| v.as_array())
        .ok_or("回复与输入不匹配")?;
    let mut out = Vec::new();
    for v in list
        .iter()
        .take(32)
        .filter_map(|v| v.as_str())
        .map(str::trim)
    {
        if !v.is_empty()
            && v != q
            && navigation::valid_label(v, 80)
            && out.iter().all(|item: &String| item != v)
        {
            out.push(v.to_string());
            if out.len() == 4 {
                break;
            }
        }
    }
    Ok(out)
}
async fn request(addr: String, proxy: String, q: String) -> Suggestions {
    if !valid_endpoint(&addr) || !valid_route(&proxy) || proxy == "pause" {
        return Err("当前线路不可用".into());
    }
    let address = navigation::search(&addr, &q)?;
    let mut builder = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(2))
        .timeout(Duration::from_secs(3))
        .pool_max_idle_per_host(0);
    if !proxy.is_empty() {
        let route = reqwest::Proxy::all(proxy.replacen("socks5://", "socks5h://", 1))
            .map_err(|_| "线路暂不可用")?;
        builder = builder.proxy(route)
    }
    let client = builder.build().map_err(|_| "建议服务不可用")?;
    let mut resp = client
        .get(address)
        .header("Accept", "application/x-suggestions+json, application/json")
        .send()
        .await
        .map_err(|_| "建议服务无响应")?;
    if !resp.status().is_success() || resp.content_length().is_some_and(|v| v > MAX_REPLY as u64) {
        return Err("建议服务没有可用结果".into());
    }
    let mut data = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|_| "建议响应读取中断")? {
        if data.len() + chunk.len() > MAX_REPLY {
            return Err("建议内容过长".into());
        }
        data.extend_from_slice(&chunk)
    }
    decode(&data, &q)
}
pub(super) struct Remote {
    since: Instant,
    revision: u64,
    serial: Id,
    recv: Option<(oneshot::Receiver<Suggestions>, AbortHandle)>,
    ready: bool,
    pub values: Vec<String>,
    pub message: Option<String>,
}
impl Drop for Remote {
    fn drop(&mut self) {
        if let Some((_, handle)) = self.recv.take() {
            handle.abort()
        }
    }
}
impl Finder {
    fn eligible<'a>(&self, c: &'a Core) -> Option<(&'a Environment, &'a str)> {
        let p = &c.b.prefs.lookup;
        let endpoint = p.endpoint.as_deref()?;
        if !p.suggest || !matches!(self.field, Some(Field::Home | Field::Search)) || self.window {
            return None;
        }
        let target = self.target?;
        c.b.resolve(target).ok()?;
        let env = c.b.env(target.environment)?;
        if env.private
            || !env.ready()
            || env.proxy.is_empty() && !matches!(env.binding.choice, crate::network::Choice::Direct | crate::network::Choice::System)
        {
            return None;
        }
        if env.binding.temporary_until != 0 && now() >= env.binding.temporary_until {
            return None;
        }
        Some((env, endpoint))
    }
    pub(super) fn schedule_online(&mut self, c: &Core) {
        if let Some((env, _)) = self.eligible(c)
            && suitable(&self.query)
        {
            self.remote = Some(Remote {
                since: Instant::now(),
                revision: env.revision,
                serial: self.serial,
                recv: None,
                ready: false,
                values: vec![],
                message: None,
            })
        }
    }
    pub(super) fn poll_online(&mut self, c: &Core) -> bool {
        let Some(current) = self.remote.as_ref() else {
            return false;
        };
        let Some((env, addr)) = self
            .eligible(c)
            .filter(|(env, _)| env.revision == current.revision && current.serial == self.serial)
        else {
            self.remote = None;
            self.rebuild(c);
            return true;
        };
        if current.ready || current.since.elapsed() < PAUSE {
            return false;
        }
        let remote = self.remote.as_mut().unwrap();
        if let Some((rx, _)) = &mut remote.recv {
            let reply = match rx.try_recv() {
                Ok(value) => value,
                Err(oneshot::error::TryRecvError::Empty) => return false,
                Err(_) => Err("建议请求已中断".into()),
            };
            remote.recv = None;
            remote.ready = true;
            match reply {
                Ok(rows) => remote.values = rows,
                Err(error) => remote.message = Some(error),
            }
            self.rebuild(c);
            return true;
        }
        let q = self.query.trim().to_owned();
        let addr = addr.to_owned();
        let proxy = env.proxy.clone();
        let (tx, rx) = oneshot::channel();
        let job = c.tasks.spawn(async move {
            let _ = tx.send(request(addr, proxy, q).await);
        });
        remote.recv = Some((rx, job.abort_handle()));
        true
    }
    pub(super) fn online_term(&self, c: &Core, idx: usize) -> Fallible<String> {
        let (env, _) = self.eligible(c).ok_or("建议端点或当前环境已变化")?;
        self.remote
            .as_ref()
            .filter(|v| v.serial == self.serial && v.revision == env.revision)
            .and_then(|v| v.values.get(idx))
            .cloned()
            .ok_or_else(|| "原建议已收回，请重新选择".into())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_implicit_navigation() {
        for key in [
            "https://site.test",
            "gh.com",
            "/gh",
            "token abcd",
            "sk-abc9",
            "@下载 密钥",
            "上周看的 Rust",
            "隐私\n资料",
            "13701234567",
        ] {
            assert!(!suitable(key), "{key}")
        }
        assert!(suitable("本地笔记"));
        let list = decode(
            br#"["zhi",["zhi","a","b","a","a\nb","https://example.test","d","ignored"]]"#,
            "zhi",
        )
        .unwrap();
        assert_eq!(list, ["a", "b", "https://example.test", "d"]);
        assert!(decode(br#"["other",["b"]]"#, "zhi").is_err());
        assert!(!valid_endpoint("https://%s.service/?q=%s"));
        assert!(!valid_endpoint("https://test.local/?q=%s&token=x"));
    }
}
