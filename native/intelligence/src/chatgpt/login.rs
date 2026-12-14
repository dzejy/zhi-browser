use super::*;
use std::{collections::BTreeMap, net::TcpListener, time::Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use url::{Url, form_urlencoded};

const AUTHORIZE: &str = "https://auth.openai.com/api/accounts/authorize";
const SCOPES: &str =
    "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
const CALLBACK: &str = "/auth/callback";
const RANDOM: &str = "无法获得登录所需的系统随机数";
const TIMEOUT: &str = "本次登录已超时，旧授权不会被替换";
const WINDOW: Duration = Duration::from_secs(180);

/// Generate once per local installation, before the first authorization.
/// Store the identifier separately from each encrypted account record.
pub fn new_chat_host_id() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| RANDOM)?;
    format_host(bytes)
}
/// Use the installation's separate, randomly generated 16-byte identifier.
/// It must not be derived from a device serial, username or account.
pub fn chat_host_id_from_hex(random_id: &str) -> Result<String, String> {
    if random_id.len() != 32 || !random_id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(INVALID.into());
    }
    let value = u128::from_str_radix(random_id, 16).map_err(|_| INVALID)?;
    format_host(value.to_be_bytes())
}
fn format_host(mut bytes: [u8; 16]) -> Result<String, String> {
    if bytes.iter().all(|b| *b == 0) {
        return Err(INVALID.into());
    }
    bytes[6] = bytes[6] & 0x0f | 0x40;
    bytes[8] = bytes[8] & 0x3f | 0x80;
    let hex = format!("{:032x}", u128::from_be_bytes(bytes));
    Ok(format!(
        "urn:uuid:{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}
pub(super) fn valid_host(host: &str) -> bool {
    let Some(id) = host.strip_prefix("urn:uuid:") else {
        return false;
    };
    let b = id.as_bytes();
    b.len() == 36
        && b[14] == b'4'
        && matches!(b[19], b'8' | b'9' | b'a' | b'b')
        && b.iter().enumerate().all(|(i, v)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                *v == b'-'
            } else {
                v.is_ascii_hexdigit()
            }
        })
}
fn random() -> Result<Zeroizing<String>, String> {
    let mut bytes = Zeroizing::new([0u8; 32]);
    getrandom::fill(bytes.as_mut()).map_err(|_| RANDOM)?;
    Ok(Zeroizing::new(URL_SAFE_NO_PAD.encode(&bytes[..])))
}
struct Returning {
    client_id: String,
    subject: String,
    owner: Arc<SingleOwner>,
    old: Arc<AtomicBool>,
}
struct Attempt {
    host: String,
    account: u64,
    previous: Option<Returning>,
    authority: String,
    callback: String,
    nonce: Zeroizing<String>,
    state: Zeroizing<String>,
    verifier: Zeroizing<String>,
}
enum Callback {
    Ignore,
    Denied,
    Invalid,
    Approved {
        code: Zeroizing<String>,
        client_id: String,
    },
}

impl Attempt {
    fn new(
        host: &str,
        account: u64,
        previous: Option<&ChatAccount>,
        port: u16,
    ) -> Result<Self, String> {
        if !valid_host(host) || account == 0 || port == 0 {
            return Err(INVALID.into());
        }
        let previous = if let Some(old) = previous {
            if old.id() != account || old.record.host != host {
                return Err(INVALID.into());
            }
            Some(Returning {
                client_id: old.record.client_id.clone(),
                subject: old.record.identity.subject.clone(),
                owner: old.guard.clone(),
                old: old.active.clone(),
            })
        } else {
            None
        };
        let authority = format!("127.0.0.1:{port}");
        Ok(Self {
            host: host.to_string(),
            account,
            previous,
            callback: format!("http://{authority}{CALLBACK}"),
            authority,
            nonce: random()?,
            state: random()?,
            verifier: random()?,
        })
    }
    fn authorize(&self) -> Result<Zeroizing<String>, String> {
        let mut url = Url::parse(AUTHORIZE).map_err(|_| INVALID)?;
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(self.verifier.as_bytes()));
        {
            let mut query = url.query_pairs_mut();
            if let Some(previous) = &self.previous {
                // Show the account selector. No bearer token, ID token,
                // email, or reusable credential enters the browser URL.
                query.append_pair("client_id", &previous.client_id);
            } else {
                query
                    .append_pair("client_id", DYNAMIC)
                    .append_pair("agent_name_hint", "Zhi Browser");
            }
            query
                .append_pair("ext_agent_host_id", &self.host)
                .append_pair("response_type", "code")
                .append_pair("redirect_uri", &self.callback)
                .append_pair("scope", SCOPES)
                .append_pair("resource", RESOURCE)
                .append_pair("state", &self.state)
                .append_pair("nonce", &self.nonce)
                .append_pair("code_challenge", &challenge)
                .append_pair("code_challenge_method", "S256");
        }
        Ok(Zeroizing::new(url.into()))
    }

    fn parse(&self, raw: &str) -> Callback {
        if raw.len() > 16 * 1024 || !raw.ends_with("\r\n\r\n") {
            return Callback::Ignore;
        }
        let mut lines = raw.split("\r\n");
        let Some(line) = lines.next() else {
            return Callback::Ignore;
        };
        let Some(query) = line
            .strip_prefix("GET /auth/callback?")
            .and_then(|s| s.strip_suffix(" HTTP/1.1"))
        else {
            return Callback::Ignore;
        };
        if !query.bytes().all(|x| x.is_ascii_graphic() && x != b'#') {
            return Callback::Ignore;
        }
        let mut host = None;
        for line in lines.take_while(|s| !s.is_empty()) {
            let Some((name, value)) = line.split_once(':') else {
                return Callback::Ignore;
            };
            if name.eq_ignore_ascii_case("host") && host.replace(value.trim()).is_some() {
                return Callback::Ignore;
            }
        }
        if host != Some(&self.authority) {
            return Callback::Ignore;
        }
        let mut params = BTreeMap::new();
        for (key, value) in form_urlencoded::parse(query.as_bytes()) {
            if params.insert(key, value).is_some() {
                return Callback::Ignore;
            }
        }
        if params.get("state").map(|v| v.as_ref()) != Some(self.state.as_str()) {
            return Callback::Ignore;
        }
        if params.contains_key("error") {
            return Callback::Denied;
        }
        let Some(code) = params.get("code").filter(|s| safe_token(s)) else {
            return Callback::Invalid;
        };
        let issued = params.get("client_id").map(|v| v.as_ref());
        let client_id = match &self.previous {
            Some(p) if issued.is_none_or(|id| id == p.client_id) => &p.client_id,
            None if issued.is_some_and(valid_client) => issued.unwrap(),
            _ => return Callback::Invalid,
        };
        Callback::Approved {
            code: Zeroizing::new(code.to_string()),
            client_id: client_id.to_string(),
        }
    }

    fn finish(
        self,
        client_id: String,
        identity: Identity,
        session: Session,
    ) -> Result<ChatAccount, String> {
        if self
            .previous
            .as_ref()
            .is_some_and(|p| p.subject != identity.subject || p.client_id != client_id)
        {
            return Err("当前登录身份不属于所选账号，已保留原连接".into());
        }
        let record = Record {
            version: 1,
            host: self.host,
            id: self.account,
            client_id,
            identity,
            session: Some(session),
        };
        let owner = self.previous.as_ref().map(|p| p.owner.clone());
        let account = ChatAccount::from_record(record, owner)?;
        if let Some(old) = self.previous {
            old.old.store(false, Ordering::Release);
        }
        Ok(account)
    }
}

pub struct ChatLogin {
    listener: TcpListener,
    attempt: Attempt,
    route: Route,
    url: Zeroizing<String>,
    created: Instant,
}
impl ChatLogin {
    pub fn begin(
        host: &str,
        account: u64,
        previous: Option<&ChatAccount>,
        route: &Route,
    ) -> Result<Self, String> {
        route.label()?;
        let listener =
            TcpListener::bind(("127.0.0.1", 0)).map_err(|_| "无法建立本次登录的回环接收端")?;
        listener.set_nonblocking(true).map_err(|_| NETWORK)?;
        let port = listener.local_addr().map_err(|_| NETWORK)?.port();
        let attempt = Attempt::new(host, account, previous, port)?;
        let url = attempt.authorize()?;
        Ok(Self {
            listener,
            attempt,
            route: route.clone(),
            url,
            created: Instant::now(),
        })
    }

    /// Send directly to the external system browser. Never put URLs carrying
    /// state and nonce in the app's navigation history, telemetry or clipboard.
    pub fn authorization_url(&self) -> &str {
        &self.url
    }

    pub async fn complete(self, current_route: &Route) -> Result<ChatAccount, String> {
        if *current_route != self.route {
            return Err("授权期间线路改变，请重新登录".into());
        }
        let remaining = WINDOW.checked_sub(self.created.elapsed()).ok_or(TIMEOUT)?;
        let callback = tokio::time::timeout(remaining, listen(self.listener, &self.attempt))
            .await
            .map_err(|_| TIMEOUT)??;
        let (code, client_id) = match callback {
            Callback::Approved { code, client_id } => (code, client_id),
            Callback::Denied => return Err("用户或服务商拒绝授权，未请求令牌".into()),
            _ => return Err(INVALID.into()),
        };
        let a = self.attempt;
        let reply = request_token(
            current_route,
            &[
                ("grant_type", "authorization_code"),
                ("client_id", &client_id),
                ("code", &code),
                ("code_verifier", &a.verifier),
                ("redirect_uri", &a.callback),
                ("resource", RESOURCE),
            ],
            false,
        )
        .await?;
        let session = reply.session(None, &a.nonce, unix()?)?;
        let info = identity(
            current_route,
            &session.id_token,
            &client_id,
            &a.nonce,
            false,
        )
        .await?;
        a.finish(client_id, info, session)
    }
}

async fn listen(socket: TcpListener, attempt: &Attempt) -> Result<Callback, String> {
    let server = tokio::net::TcpListener::from_std(socket).map_err(|_| NETWORK)?;
    for _ in 0..24 {
        let (mut stream, addr) = server.accept().await.map_err(|_| NETWORK)?;
        if !addr.ip().is_loopback() {
            continue;
        }
        let body = async {
            let mut request = Zeroizing::new(Vec::new());
            let mut bytes = Zeroizing::new([0u8; 1024]);
            while request.len() < 16 * 1024 {
                let count = stream.read(bytes.as_mut()).await.ok()?;
                if count == 0 {
                    return None;
                }
                request.extend_from_slice(&bytes[..count]);
                if request.ends_with(b"\r\n\r\n") {
                    break;
                }
            }
            let callback = attempt.parse(std::str::from_utf8(&request).ok()?);
            let (status, text) = if matches!(callback, Callback::Ignore) {
                ("400 Bad Request", "Invalid callback.")
            } else {
                (
                    "200 OK",
                    "Return to Zhi Browser to check the authorization result.",
                )
            };
            let answer = format!(
                "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Security-Policy: default-src 'none'; frame-ancestors 'none'\r\nReferrer-Policy: no-referrer\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{text}",
                text.len()
            );
            let _ = stream.write_all(answer.as_bytes()).await;
            Some(callback)
        };
        if let Ok(Some(callback)) = tokio::time::timeout(Duration::from_secs(3), body).await
            && !matches!(callback, Callback::Ignore)
        {
            return Ok(callback);
        }
    }
    Err(INVALID.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn parse_url(a: &Attempt) -> BTreeMap<String, String> {
        Url::parse(&a.authorize().unwrap())
            .unwrap()
            .query_pairs()
            .into_owned()
            .collect()
    }
    #[test]
    fn registration_callback_binds_host_state_and_client() {
        let raw = "123456789abcdef0123456789abcdef0";
        let stable = chat_host_id_from_hex(raw).unwrap();
        assert!(valid_host(&stable));
        assert_eq!(chat_host_id_from_hex(raw).unwrap(), stable);
        assert!(chat_host_id_from_hex("not-an-installation-id").is_err());
        let host = new_chat_host_id().unwrap();
        let a = Attempt::new(&host, 79, None, 32199).unwrap();
        let b = Attempt::new(&host, 79, None, 32200).unwrap();
        let params = parse_url(&a);
        assert_eq!(params["client_id"], DYNAMIC);
        assert_eq!(params["agent_name_hint"], "Zhi Browser");
        assert_eq!(params["ext_agent_host_id"], host);
        assert_eq!(
            params["redirect_uri"],
            "http://127.0.0.1:32199/auth/callback"
        );
        assert_eq!(params["scope"], SCOPES);
        assert_eq!(params["resource"], RESOURCE);
        assert_eq!(params["code_challenge_method"], "S256");
        assert_eq!(
            params["code_challenge"],
            URL_SAFE_NO_PAD.encode(Sha256::digest(a.verifier.as_bytes()))
        );
        for key in ["state", "nonce", "code_challenge"] {
            assert_ne!(params[key], parse_url(&b)[key])
        }
        let callback = |query: &str, addr: &str| {
            format!("GET /auth/callback?{query} HTTP/1.1\r\nHost: {addr}\r\n\r\n")
        };
        let base = format!("state={}&code=fixture", a.state.as_str());
        let valid = format!("{base}&client_id=oaiapp_abc");
        assert!(matches!(
            a.parse(&callback(&valid, &a.authority)),
            Callback::Approved { .. }
        ));
        assert!(matches!(
            a.parse(&callback(&valid, "localhost:32199")),
            Callback::Ignore
        ));
        assert!(matches!(
            a.parse(&callback(&format!("{valid}&state=wrong"), &a.authority)),
            Callback::Ignore
        ));
        assert!(matches!(
            a.parse(&callback(&base, &a.authority)),
            Callback::Invalid
        ));
        assert!(matches!(
            a.parse(&callback(
                &format!("{base}&client_id={DYNAMIC}"),
                &a.authority
            )),
            Callback::Invalid
        ));
        assert!(matches!(
            a.parse(&callback(
                &format!("{base}&error=access_denied"),
                &a.authority
            )),
            Callback::Denied
        ));
        assert!(matches!(
            b.parse(&callback(&valid, &b.authority)),
            Callback::Ignore
        ));
    }

    #[cfg(windows)]
    #[test]
    fn returning_registration_preserves_identity_and_never_leaks_a_login_hint() {
        let host = new_chat_host_id().unwrap();
        let previous =
            ChatAccount::from_record(super::super::tests::fake_record(&host, 144), None).unwrap();
        let a = Attempt::new(&host, 144, Some(&previous), 31000).unwrap();
        let params = parse_url(&a);
        assert_eq!(params["client_id"], "oaiapp_fixture");
        for key in [
            "id_token_hint",
            "agent_name_hint",
            "login_hint",
            "access_token",
            "refresh_token",
        ] {
            assert!(!params.contains_key(key))
        }
        let callback = |other: &str| {
            format!(
                "GET /auth/callback?state={}&code=fake{other} HTTP/1.1\r\nHost: 127.0.0.1:31000\r\n\r\n",
                params["state"]
            )
        };
        assert!(matches!(a.parse(&callback("")), Callback::Approved { .. }));
        assert!(matches!(
            a.parse(&callback("&client_id=oaiapp_other")),
            Callback::Invalid
        ));
        let mut record = super::super::tests::fake_record(&host, 144);
        record.identity.subject = "other".into();
        assert!(
            a.finish(record.client_id, record.identity, record.session.unwrap())
                .is_err()
        );
        assert!(previous.signed_in());
    }
    #[test]
    fn loopback_denial_is_terminal_without_exchange() {
        let login =
            ChatLogin::begin(&new_chat_host_id().unwrap(), 8, None, &Route::Direct).unwrap();
        let callback = format!(
            "GET /auth/callback?state={}&error=access_denied HTTP/1.1\r\nHost: {}\r\n\r\n",
            login.attempt.state.as_str(),
            login.attempt.authority
        );
        let addr = login.listener.local_addr().unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let write = async {
                let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
                stream.write_all(callback.as_bytes()).await.unwrap();
                let mut answer = String::new();
                stream.read_to_string(&mut answer).await.unwrap();
                assert!(answer.contains("Cache-Control: no-store") && !answer.contains("state="));
            };
            let (result, _) = tokio::join!(login.complete(&Route::Direct), write);
            assert!(matches!(result,Err(message) if message.contains("拒绝")));
            assert!(tokio::net::TcpStream::connect(addr).await.is_err());
        });
        println!("T10 local OAuth denial received, protected callback closed, token exchanges=0");
    }
}
