//! Read only the current user's Windows Internet Options. Neither process-wide
//! proxy variables nor WinHTTP service settings reflect the user's browser.
use super::*;
use windows_sys::Win32::{
    Foundation::GlobalFree,
    Networking::WinHttp::{
        WINHTTP_CURRENT_USER_IE_PROXY_CONFIG, WinHttpGetIEProxyConfigForCurrentUser,
    },
};

const UNSUPPORTED: &str =
    "系统代理不属于支持的本机线路，已暂停。请检查 Windows 代理设置或选择独立线路。";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Settings {
    pub address: String,
    exceptions: Vec<String>,
}

fn endpoint(value: &str) -> Fallible<String> {
    let v = value.trim().to_ascii_lowercase();
    let (scheme, host) = v.split_once("://").unwrap_or(("http", &v));
    let host = host.strip_suffix('/').unwrap_or(host);
    let port = host
        .strip_prefix("127.0.0.1:")
        .or_else(|| host.strip_prefix("localhost:"))
        .ok_or(UNSUPPORTED)?;
    let url = format!("{scheme}://127.0.0.1:{port}");
    valid_route(&url)
        .then_some(url)
        .ok_or_else(|| UNSUPPORTED.into())
}

impl Settings {
    fn parse(server: &str, bypass: &str, pac: bool) -> Fallible<Self> {
        if pac {
            return Err("系统使用自动配置脚本，无法核对固定出口。已暂停，未改用直连。".into());
        }
        let server = server.trim();
        if server.is_empty() {
            return Ok(Self::default());
        }
        let address = if server.contains('=') {
            let (mut http, mut https) = (None, None);
            for entry in server.split(';').map(str::trim).filter(|v| !v.is_empty()) {
                let (kind, value) = entry.split_once('=').ok_or(UNSUPPORTED)?;
                match kind.trim().to_ascii_lowercase().as_str() {
                    "http" if http.is_none() => http = Some(endpoint(value)?),
                    "https" if https.is_none() => https = Some(endpoint(value)?),
                    "ftp" => (),
                    _ => return Err(UNSUPPORTED.into()),
                }
            }
            if http != https {
                return Err(UNSUPPORTED.into());
            }
            http.ok_or(UNSUPPORTED)?
        } else {
            endpoint(server)?
        };
        let mut exceptions: Vec<String> = vec![
            "localhost".into(),
            "*.localhost".into(),
            "127.*".into(),
            "[::1]".into(),
        ];
        for spec in bypass
            .split([';', ','])
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let rule = spec.to_ascii_lowercase();
            if rule == "<-loopback>" {
                exceptions.retain(|v| {
                    !matches!(v.as_str(), "localhost" | "*.localhost" | "127.*" | "[::1]")
                });
                continue;
            }
            // Never copy arbitrary policy strings into the CEF preference.
            if rule.len() > 255
                || exceptions.len() > 256
                || (rule != "<local>"
                    && (!rule
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"*.-_:[]".contains(&c))
                        || rule == "*"))
            {
                return Err(UNSUPPORTED.into());
            }
            if !exceptions.contains(&rule) {
                exceptions.push(rule);
            }
        }
        Ok(Self {
            address,
            exceptions,
        })
    }

    pub fn web_bypass(&self) -> String {
        // Restrict exceptions to HTTP(S). ws/wss must always reach our gate.
        self.exceptions
            .iter()
            .filter(|v| *v != "<local>")
            .flat_map(|host| [format!("http://{host}"), format!("https://{host}")])
            .collect::<Vec<_>>()
            .join(";")
    }

    pub fn bypass(&self, host: &str, port: u16) -> bool {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        let authority = if host.contains(':') {
            format!("[{host}]")
        } else {
            host.clone()
        };
        self.exceptions.iter().any(|pattern| {
            if pattern == "<local>" {
                return !host.contains(['.', ':']);
            }
            let (mask, target) = match pattern.rsplit_once(':') {
                Some((mask, p)) if !pattern.ends_with(']') => (mask, p.parse::<u16>().ok()),
                _ => (pattern.as_str(), Some(port)),
            };
            if target != Some(port) {
                return false;
            }
            let mut parts = mask.split('*');
            let first = parts.next().unwrap_or_default();
            let Some(mut rest) = authority.strip_prefix(first) else {
                return false;
            };
            let Some(last) = parts.next_back() else {
                return rest.is_empty();
            };
            for part in parts {
                let Some((_, next)) = rest.split_once(part) else {
                    return false;
                };
                rest = next;
            }
            rest.ends_with(last)
        })
    }
}

fn read() -> Fallible<Settings> {
    #[cfg(feature = "qa")]
    if std::env::args_os()
        .take_while(|v| v != "--")
        .any(|v| v == "--qa-system-proxy")
    {
        let fixture = crate::profile()?.join("qa-system-proxy.txt");
        let text = std::fs::read_to_string(fixture).map_err(|_| "缺少隔离线路样本")?;
        let mut lines = text.lines();
        let server = lines.next().ok_or("无效的隔离线路样本")?;
        return Settings::parse(
            if server == "off" { "" } else { server },
            lines.next().unwrap_or(""),
            false,
        );
    }
    let mut config = WINHTTP_CURRENT_USER_IE_PROXY_CONFIG::default();
    // SAFETY: WinHTTP returns three optional, NUL-terminated GlobalAlloc
    // buffers. Copy before freeing each buffer, including on decode failure.
    unsafe {
        if WinHttpGetIEProxyConfigForCurrentUser(&mut config) == 0 {
            return Err("无法读取 Windows 代理设置，已暂停联网。".into());
        }
        let copy = |ptr: *mut u16| {
            if ptr.is_null() {
                return Ok(String::new());
            }
            let mut len = 0;
            while len < 32768 && *ptr.add(len) != 0 {
                len += 1;
            }
            if len == 32768 {
                return Err(UNSUPPORTED);
            }
            String::from_utf16(std::slice::from_raw_parts(ptr, len)).map_err(|_| UNSUPPORTED)
        };
        let server = copy(config.lpszProxy);
        let bypass = copy(config.lpszProxyBypass);
        let pac = !config.lpszAutoConfigUrl.is_null() && *config.lpszAutoConfigUrl != 0;
        for ptr in [
            config.lpszProxy,
            config.lpszProxyBypass,
            config.lpszAutoConfigUrl,
        ] {
            if !ptr.is_null() {
                GlobalFree(ptr.cast());
            }
        }
        Settings::parse(&server?, &bypass?, pac)
    }
}

// The worker is shared by all ordinary environments. Preserve both success
// and failure transitions, and never race a partial registry read on the UI.
fn observe(
    mut sample: impl FnMut() -> Fallible<Settings>,
    mut again: impl FnMut() -> bool,
    tx: mpsc::Sender<Signal>,
) {
    let mut last = None;
    loop {
        let next = sample();
        if last.as_ref() != Some(&next) {
            if tx.send(Signal::Windows(next.clone())).is_err() {
                break;
            }
            last = Some(next);
        }
        if !again() {
            break;
        }
    }
}

impl Network {
    pub(super) fn system_settings(&self, e: &Environment) -> Option<&Settings> {
        self.windows
            .as_ref()?
            .as_ref()
            .ok()
            .filter(|s| e.binding.choice == Choice::System && e.proxy == s.address)
    }
    pub(super) fn watch_windows(&mut self) -> Fallible {
        if !self.watching {
            let stop = self.stop.clone();
            self.spawn(move |tx| observe(read, || stop.pause(10), tx))?;
            self.watching = true;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changes_switch_routes_once_and_fail_closed_until_recovery() {
        let mut states = [
            "",
            "127.0.0.1:8400",
            "127.0.0.1:8400",
            "127.0.0.1:8401",
            "bad",
            "bad",
            "",
        ]
        .into_iter();
        let (tx, rx) = mpsc::channel();
        let mut remaining = states.len();
        observe(
            || Settings::parse(states.next().unwrap(), "", false),
            || {
                remaining -= 1;
                remaining > 0
            },
            tx,
        );
        let signals = rx
            .into_iter()
            .map(|s| match s {
                Signal::Windows(result) => result.map(|v| v.address).ok(),
                _ => unreachable!(),
            })
            .collect::<Vec<_>>();
        assert_eq!(
            signals,
            vec![
                Some(String::new()),
                Some("http://127.0.0.1:8400".into()),
                Some("http://127.0.0.1:8401".into()),
                None,
                Some(String::new())
            ]
        );
    }
    #[test]
    fn follows_explicit_windows_settings_without_reading_process_proxy_variables() {
        assert_eq!(Settings::parse("", "", false).unwrap(), Settings::default());
        let s = Settings::parse(
            "127.0.0.1:8123",
            "<local>;192.168.*;*.example.org;foo.invalid:444",
            false,
        )
        .unwrap();
        assert_eq!(s.address, "http://127.0.0.1:8123");
        assert!(s.bypass("127.0.0.1", 80) && s.bypass("::1", 443) && s.bypass("printer", 80));
        assert!(s.bypass("192.168.0.1", 80) && s.bypass("www.example.org", 443));
        assert!(s.bypass("foo.invalid", 444) && !s.bypass("foo.invalid", 443));
        assert!(!s.bypass("example.org.invalid", 443));
        assert!(s.web_bypass().contains("https://*.example.org"));
        assert!(!s.web_bypass().contains("ws:"));
        assert_eq!(
            Settings::parse("http=localhost:123; HTTPS=http://127.0.0.1:123;", "", false)
                .unwrap()
                .address,
            "http://127.0.0.1:123"
        );
        assert_eq!(
            Settings::parse("socks5://127.0.0.1:123", "", false)
                .unwrap()
                .address,
            "socks5://127.0.0.1:123"
        );
    }
    #[test]
    fn no_unannounced_fallback_for_unknown_or_ambiguous_settings() {
        for bad in [
            "remote:80",
            "http://a@127.0.0.1:1",
            "127.0.0.1:0",
            "127.0.0.1:65536",
            "127.0.0.1:1/path",
            "http=127.0.0.1:1;https=127.0.0.1:2",
            "http=127.0.0.1:1",
        ] {
            assert!(Settings::parse(bad, "", false).is_err());
        }
        assert!(Settings::parse("", "", true).is_err());
        assert!(Settings::parse("127.0.0.1:80", "ws://*", false).is_err());
    }
}
