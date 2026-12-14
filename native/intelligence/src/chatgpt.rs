//! Optional, local personal-use Sign in with ChatGPT. No web cookies,
//! developer-client config, clipboard, implicit sign-in or API-key fallback.
//! Registration is never attempted at startup. The host opens the URL in
//! the system browser only after an explicit user action and runs the future
//! off the UI thread. Dropping the future closes the loopback listener.
use crate::{
    Connection, Credential, Protocol, Research, Route,
    research::client,
    vault::{self, PlanPermit},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use zeroize::{Zeroize, Zeroizing};

mod login;
#[cfg(test)]
mod tests;
mod verification;
pub use login::{ChatLogin, chat_host_id_from_hex, new_chat_host_id};
const ISSUER: &str = "https://auth.openai.com";
const RESOURCE: &str = "https://api.openai.com/v1";
const TOKEN: &str = "https://auth.openai.com/api/accounts/oauth/token";
const REVOKE: &str = "https://auth.openai.com/api/accounts/oauth/revoke";
const JWKS: &str = "https://auth.openai.com/.well-known/jwks.json";
const MODELS: &str = "https://api.openai.com/v1/models";
const DYNAMIC: &str = "dynamic_agent_client";
const INVALID: &str = "无法核实登录身份、主机或授权响应，未启用套餐";
const NETWORK: &str = "授权服务连接中断，请核对网络与当前账号";
const ACCESS: &str = "此账号未授予可用的套餐权限或令牌已到期，未发送";
const ROTATE: &str = "套餐授权已失效，请使用原账号重新登录";
const BUSY: &str = "该套餐账号已由另一进程管理，请先结束原会话";

fn unix() -> Result<u64, String> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|t| t.as_secs())
        .map_err(|_| "系统时间异常".into())
}
fn valid_client(id: &str) -> bool {
    id != DYNAMIC
        && (3..=256).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
}
fn safe_token(token: &str) -> bool {
    (1..=48 * 1024).contains(&token.len()) && token.bytes().all(|b| b.is_ascii_graphic())
}
fn binding(host: &str, id: u64) -> String {
    format!("Zhi5/SIWC/{host}/{id}")
}
fn fingerprint(host: &str, client: &str, sub: &str) -> String {
    format!(
        "{:x}",
        Sha256::digest(format!("{host}\n{client}\n{sub}").as_bytes())
    )
}
async fn bounded(mut res: reqwest::Response, max: usize) -> Result<Zeroizing<Vec<u8>>, String> {
    let mut data = Zeroizing::new(Vec::new());
    while let Some(chunk) = res.chunk().await.map_err(|_| NETWORK)? {
        if data.len() + chunk.len() > max {
            return Err(INVALID.into());
        }
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

#[derive(Serialize, Deserialize)]
struct Identity {
    subject: String,
    email: Option<String>,
}
#[derive(Serialize, Deserialize)]
struct Session {
    access: String,
    refresh: String,
    id_token: String,
    scopes: Vec<String>,
    expires: u64,
    nonce: String,
}
impl Drop for Session {
    fn drop(&mut self) {
        self.access.zeroize();
        self.refresh.zeroize();
        self.id_token.zeroize();
        self.nonce.zeroize();
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    version: u32,
    host: String,
    id: u64,
    client_id: String,
    identity: Identity,
    session: Option<Session>,
}
#[derive(Deserialize)]
struct TokenReply {
    access_token: String,
    refresh_token: Option<String>,
    id_token: Option<String>,
    token_type: Option<String>,
    scope: Option<String>,
    expires_in: u64,
}
impl Drop for TokenReply {
    fn drop(&mut self) {
        self.access_token.zeroize();
        self.refresh_token.zeroize();
        self.id_token.zeroize();
    }
}
impl TokenReply {
    fn session(&self, old: Option<&Session>, nonce: &str, now: u64) -> Result<Session, String> {
        if !safe_token(&self.access_token)
            || self.expires_in == 0
            || self
                .token_type
                .as_ref()
                .is_some_and(|ty| !ty.eq_ignore_ascii_case("bearer"))
        {
            return Err(INVALID.into());
        }
        let refresh = self
            .refresh_token
            .as_deref()
            .or_else(|| old.map(|s| s.refresh.as_str()))
            .unwrap_or("");
        if !refresh.is_empty() && !safe_token(refresh) {
            return Err(INVALID.into());
        }
        let id_token = self
            .id_token
            .as_deref()
            .or_else(|| old.map(|s| s.id_token.as_str()))
            .ok_or(INVALID)?;
        if !safe_token(id_token) {
            return Err(INVALID.into());
        }
        let scopes: Vec<_> = match &self.scope {
            Some(scope) => scope.split_ascii_whitespace().map(str::to_owned).collect(),
            None => old.map(|s| s.scopes.clone()).ok_or(INVALID)?,
        };
        if scopes.len() > 64 || scopes.iter().any(|s| s.len() > 256) {
            return Err(INVALID.into());
        }
        Ok(Session {
            access: self.access_token.clone(),
            refresh: refresh.into(),
            id_token: id_token.into(),
            scopes,
            expires: now.checked_add(self.expires_in).ok_or(INVALID)?,
            nonce: nonce.into(),
        })
    }
}

#[derive(Deserialize)]
struct ErrorCode {
    error: String,
}
fn invalid_refresh(raw: &[u8]) -> bool {
    serde_json::from_slice::<ErrorCode>(raw).is_ok_and(|v| {
        matches!(
            v.error.as_str(),
            "invalid_grant"
                | "invalid_refresh_token"
                | "token_expired"
                | "refresh_token_expired"
                | "refresh_token_invalidated"
                | "refresh_token_reused"
        )
    })
}

async fn request_token(
    route: &Route,
    body: &[(&str, &str)],
    refresh: bool,
) -> Result<TokenReply, String> {
    let res = client(route, 20)?
        .post(TOKEN)
        .form(body)
        .send()
        .await
        .map_err(|_| NETWORK)?;
    let status = res.status().as_u16();
    let bytes = bounded(res, 160 * 1024).await?;
    if status != 200 {
        if refresh && invalid_refresh(&bytes) {
            return Err(ROTATE.into());
        }
        return Err(format!("授权服务返回 HTTP {status}，未改用个人 API"));
    }
    serde_json::from_slice(&bytes).map_err(|_| INVALID.into())
}

async fn identity(
    route: &Route,
    id_token: &str,
    client_id: &str,
    nonce: &str,
    refresh: bool,
) -> Result<Identity, String> {
    let res = client(route, 20)?
        .get(JWKS)
        .send()
        .await
        .map_err(|_| NETWORK)?;
    if res.status().as_u16() != 200 {
        return Err(INVALID.into());
    }
    let bytes = bounded(res, 512 * 1024).await?;
    verification::verify(id_token, &bytes, client_id, nonce, refresh, unix()?)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanModel {
    pub slug: String,
    pub display_name: String,
}

fn visible_models(raw: &[u8]) -> Result<Vec<PlanModel>, String> {
    let root: serde_json::Value = serde_json::from_slice(raw).map_err(|_| INVALID)?;
    let mut seen = BTreeSet::new();
    let mut visible = Vec::new();
    for item in root["models"].as_array().ok_or(INVALID)? {
        if item["visibility"] != "list" {
            continue;
        }
        let Some(slug) = item["slug"].as_str() else {
            continue;
        };
        if slug.is_empty()
            || slug.len() > 512
            || slug.contains(char::is_control)
            || !seen.insert(slug)
        {
            continue;
        }
        let title = crate::scrub::label(item["display_name"].as_str().unwrap_or(slug), 120);
        visible.push(PlanModel {
            slug: slug.into(),
            display_name: title,
        });
        if visible.len() >= 512 {
            break;
        }
    }
    if visible.is_empty() {
        return Err("此账号没有可显示的套餐模型，已暂停".into());
    }
    Ok(visible)
}

#[cfg(windows)]
struct SingleOwner(isize);
#[cfg(windows)]
impl SingleOwner {
    fn lock(id: &str) -> Result<Self, String> {
        use windows_sys::Win32::{
            Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError},
            System::Threading::CreateMutexW,
        };
        let name = format!("Local\\ZhiBrowser-SIWC-{id}\0")
            .encode_utf16()
            .collect::<Vec<_>>();
        // SAFETY: no inherited handle, no ownership tied to a calling thread.
        // Holding an exclusive reference to the named object is the lock.
        unsafe {
            let handle = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
            if handle.is_null() {
                return Err(BUSY.into());
            }
            if GetLastError() == ERROR_ALREADY_EXISTS {
                CloseHandle(handle);
                return Err(BUSY.into());
            }
            Ok(Self(handle as isize))
        }
    }
}
#[cfg(windows)]
impl Drop for SingleOwner {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0 as _);
        }
    }
}
#[cfg(not(windows))]
struct SingleOwner;
#[cfg(not(windows))]
impl SingleOwner {
    fn lock(_: &str) -> Result<Self, String> {
        Err(BUSY.into())
    }
}

/// One registration per verified account and host. Public metadata cannot be
/// used to construct a usable account. Logout retains only the registration.
pub struct ChatAccount {
    record: Record,
    guard: Arc<SingleOwner>,
    active: Arc<AtomicBool>,
    models: Vec<PlanModel>,
    model_route: Option<Route>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Logout {
    Confirmed,
    LocalOnly,
    AlreadySignedOut,
}

impl ChatAccount {
    fn from_record(record: Record, guard: Option<Arc<SingleOwner>>) -> Result<Self, String> {
        if record.version != 1
            || record.id == 0
            || !login::valid_host(&record.host)
            || !valid_client(&record.client_id)
            || record.identity.subject.is_empty()
        {
            return Err(INVALID.into());
        }
        let digest = fingerprint(&record.host, &record.client_id, &record.identity.subject);
        let guard = match guard {
            Some(g) => g,
            None => Arc::new(SingleOwner::lock(&digest)?),
        };
        Ok(Self {
            active: Arc::new(AtomicBool::new(record.session.is_some())),
            record,
            guard,
            models: vec![],
            model_route: None,
        })
    }
    pub fn id(&self) -> u64 {
        self.record.id
    }
    pub fn registration(&self) -> String {
        fingerprint(
            &self.record.host,
            &self.record.client_id,
            &self.record.identity.subject,
        )
    }
    pub fn label(&self) -> String {
        format!("ChatGPT · {}", &self.registration()[..8])
    }
    pub fn email(&self) -> Option<&str> {
        self.record.identity.email.as_deref()
    }
    pub fn signed_in(&self) -> bool {
        self.record.session.is_some() && self.active.load(Ordering::Acquire)
    }
    pub fn remaining_seconds(&self) -> Option<u64> {
        Some(
            self.record
                .session
                .as_ref()?
                .expires
                .saturating_sub(unix().ok()?),
        )
    }
    pub fn needs_refresh(&self) -> bool {
        self.record.session.as_ref().is_none_or(|s| {
            unix().is_err() || unix().unwrap_or(u64::MAX).saturating_add(120) >= s.expires
        })
    }
    pub fn can_infer(&self) -> bool {
        self.signed_in()
            && self.record.session.as_ref().is_some_and(|s| {
                ["resource.invoke", "chatgpt.tokens.use.direct"]
                    .iter()
                    .all(|scope| s.scopes.iter().any(|v| v == *scope))
                    && unix().is_ok_and(|now| now.saturating_add(10) < s.expires)
            })
    }
    pub fn models(&self) -> &[PlanModel] {
        &self.models
    }
    /// Return only Windows current-user DPAPI ciphertext. Store it atomically
    /// in the host's protected profile. The model list is never restored.
    pub fn seal(&self) -> Result<String, String> {
        if self.record.session.is_some() && !self.signed_in() {
            return Err(ROTATE.into());
        }
        let bytes = Zeroizing::new(serde_json::to_vec(&self.record).map_err(|_| INVALID)?);
        vault::seal_bytes(&binding(&self.record.host, self.id()), &bytes)
    }
    /// Save this credential-free snapshot *before* asynchronous logout or
    /// token rotation. A crash must never revive credentials being revoked.
    /// The in-memory session is retained solely for the outstanding action.
    pub fn seal_registration_only(&mut self) -> Result<String, String> {
        let old = self.record.session.take();
        let result = self.seal();
        self.record.session = old;
        result
    }
    pub fn open(host: &str, id: u64, ciphertext: &str) -> Result<Self, String> {
        if !login::valid_host(host) || id == 0 {
            return Err(INVALID.into());
        }
        let bytes = vault::open_bytes(&binding(host, id), ciphertext)?;
        let record: Record = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
        if record.host != host || record.id != id {
            return Err(INVALID.into());
        }
        Self::from_record(record, None)
    }
    fn invalidate(&mut self) {
        self.active.store(false, Ordering::Release);
        self.models.clear();
        self.model_route = None;
    }
    fn renew_permits(&mut self) {
        self.active.store(false, Ordering::Release);
        self.active = Arc::new(AtomicBool::new(self.record.session.is_some()));
    }
    /// Refreshes require exclusive mutable ownership, and a second process
    /// cannot open the same registration while this owner is alive. Persist
    /// the replacement ciphertext before allowing new requests.
    pub async fn refresh(&mut self, route: &Route, ai: &mut Research) -> Result<(), String> {
        if !self.signed_in() {
            return Err(ACCESS.into());
        }
        let old = self.record.session.as_ref().ok_or(ACCESS)?;
        if old.refresh.is_empty() {
            return Err(ROTATE.into());
        }
        let result = request_token(
            route,
            &[
                ("grant_type", "refresh_token"),
                ("client_id", &self.record.client_id),
                ("refresh_token", &old.refresh),
                ("resource", RESOURCE),
            ],
            true,
        )
        .await;
        let reply = match result {
            Err(e) if e == ROTATE => {
                self.invalidate();
                self.record.session = None;
                ai.revoke_connection(self.id());
                return Err(e);
            }
            other => other?,
        };
        if let Some(token) = &reply.id_token {
            let updated = identity(route, token, &self.record.client_id, &old.nonce, true).await?;
            if updated.subject != self.record.identity.subject {
                return Err(INVALID.into());
            }
        }
        let session = reply.session(Some(old), &old.nonce, unix()?)?;
        self.invalidate();
        ai.revoke_connection(self.id());
        self.record.session = Some(session);
        self.renew_permits();
        Ok(())
    }
    pub async fn refresh_models(&mut self, route: &Route) -> Result<&[PlanModel], String> {
        if !self.can_infer() {
            return Err(ACCESS.into());
        }
        self.renew_permits();
        self.models.clear();
        self.model_route = None;
        let token = &self.record.session.as_ref().ok_or(ACCESS)?.access;
        let res = client(route, 30)?
            .get(MODELS)
            .bearer_auth(token)
            .send()
            .await
            .map_err(|_| NETWORK)?;
        if res.status().as_u16() != 200 {
            return Err(format!(
                "套餐目录返回 HTTP {}，未切换调用路径",
                res.status().as_u16()
            ));
        }
        let body = bounded(res, 2 * 1024 * 1024).await?;
        let visible = visible_models(&body)?;
        if visible
            .iter()
            .any(|m| m.slug.contains(token) || m.display_name.contains(token))
        {
            return Err(INVALID.into());
        }
        self.models = visible;
        self.model_route = Some(route.clone());
        Ok(&self.models)
    }
    pub fn connection(&self, slug: &str) -> Result<Connection, String> {
        if !self.can_infer() || !self.models.iter().any(|m| m.slug == slug) {
            return Err(ACCESS.into());
        }
        let mut c = Connection::new(self.id(), self.label(), Protocol::Responses, RESOURCE, slug);
        c.chatgpt_registration = Some(self.registration());
        c.validate(false)?;
        Ok(c)
    }
    pub fn credential(&self, c: &Connection, r: &Route) -> Result<Credential, String> {
        if c.id != self.id()
            || c.chatgpt_registration != Some(self.registration())
            || self.model_route.as_ref() != Some(r)
            || !self.can_infer()
            || !self.models.iter().any(|m| m.slug == c.model)
        {
            return Err(ACCESS.into());
        }
        let s = self.record.session.as_ref().ok_or(ACCESS)?;
        Credential::subscription(
            c,
            &s.access,
            PlanPermit {
                model: c.model.clone(),
                route: r.clone(),
                expires: s.expires,
                active: self.active.clone(),
            },
        )
    }
    /// Drop in-flight permissions before any revocation request. One bounded
    /// backoff is for remote session cleanup only, never for billable inference.
    pub async fn sign_out(&mut self, ai: &mut Research, r: &Route) -> Logout {
        self.invalidate();
        ai.revoke_connection(self.id());
        let Some(old) = self.record.session.take() else {
            return Logout::AlreadySignedOut;
        };
        if old.refresh.is_empty() {
            return Logout::LocalOnly;
        }
        let Ok(service) = client(r, 8) else {
            return Logout::LocalOnly;
        };
        for attempt in 0..2 {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_millis(700)).await;
            }
            let form = [
                ("client_id", &self.record.client_id[..]),
                ("token", &old.refresh),
                ("token_type_hint", "refresh_token"),
            ];
            if let Ok(reply) = service.post(REVOKE).form(&form).send().await {
                if reply.status().as_u16() == 200 {
                    return Logout::Confirmed;
                }
                if !reply.status().is_server_error() {
                    break;
                }
            }
        }
        Logout::LocalOnly
    }
}
impl Drop for ChatAccount {
    fn drop(&mut self) {
        self.invalidate();
    }
}
