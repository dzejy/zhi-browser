//! Connection settings live in the profile. Secret material is separate,
//! protected by current-user DPAPI, and never rendered by the panel.
use super::*;
use zhi_intelligence::ModelDirectory;
mod web;
pub(super) use web::Website;

// This session gate is deliberately off on every process start. Account
// eligibility, resource scopes and exact model/route checks remain independent.
const SUBSCRIPTION_LIMIT: &str = "本次运行尚未启用个人套餐。请在使用已有订阅中核对授权范围。";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProviderAction {
    Edit(Option<Id>),
    Protocol(Protocol),
    Preset(usize),
    Save,
    Stream,
    Vision,
    Local,
    Usage,
    Select(Id),
    Toggle(Id),
    Default(Id, u8),
    Discover(Id),
    RestoreCatalog(Id),
    ForgetCatalog(Id),
    Test(Id, Capability),
    Model(Id, usize, Id),
    Remove(Id),
    ForgetKey(Id),
    Site(usize),
    PairSite(usize),
    SiteOpen(Id, u64, bool),
    SiteEdit(Option<(Id, u64)>),
    SiteSave,
    SiteRemove(Id, u64),
    AllowPlan(bool),
    Authorize(Option<Id>),
    Logout(Id),
    CancelLogin(Id),
}
use ProviderAction as P;
pub(super) fn service(a: P) -> Intent {
    cmd(A::Provider(a))
}

const PRESETS: [(&str, Protocol, &str, &str); 7] = [
    ("Ollama", Protocol::Ollama, "http://127.0.0.1:11434", ""),
    ("LM Studio", Protocol::Chat, "http://127.0.0.1:1234/v1", ""),
    (
        "OpenAI",
        Protocol::Responses,
        "https://api.openai.com/v1",
        "",
    ),
    (
        "Claude",
        Protocol::Anthropic,
        "https://api.anthropic.com/v1",
        "",
    ),
    (
        "Gemini",
        Protocol::Gemini,
        "https://generativelanguage.googleapis.com/v1beta",
        "",
    ),
    (
        "DeepSeek",
        Protocol::Chat,
        "https://api.deepseek.com/v1",
        "",
    ),
    ("自定义", Protocol::Chat, "", ""),
];
const WEBSITES: [(&str, &str); 6] = [
    ("ChatGPT", "https://chatgpt.com/"),
    ("Claude", "https://claude.ai/"),
    ("Gemini", "https://gemini.google.com/"),
    ("DeepSeek", "https://chat.deepseek.com/"),
    (
        "Meta Muse 说明",
        "https://www.meta.com/help/superintelligence/2124746764949121/",
    ),
    (
        "Hermes 接口文档",
        "https://hermesagent.com/docs/user-guide/features/mcp",
    ),
];
fn secret_id(c: &Connection) -> String {
    format!(
        "{}-{}",
        if c.chatgpt_registration.is_some() {
            "chatgpt"
        } else {
            "api"
        },
        c.id
    )
}
fn support(cap: Capability) -> &'static str {
    match cap {
        Capability::Text => "文字",
        Capability::Vision => "图片",
        Capability::Json => "JSON",
        Capability::ToolCall => "函数声明",
        Capability::LongContext => "长文定位",
        Capability::ProviderSearch => "联网与引用",
        Capability::Usage => "用量",
    }
}
pub(super) struct ServiceForm {
    config: Connection,
    edit: Option<Id>,
}
/// The user approves one precise configuration. A second window may
/// replace just the key without changing the visible connection values.
/// Keep a digest of the DPAPI envelope, never its cleartext or Debug form.
#[derive(PartialEq, Eq)]
pub(super) struct ServiceGuard {
    config: Connection,
    envelope: Option<[u8; 32]>,
}
impl ServiceGuard {
    pub(super) fn read(c: &Core, id: Id) -> Fallible<Self> {
        use sha2::{Digest, Sha256};
        if c.lab.login.contains_key(&id) {
            return Err("账号操作仍在进行，请等候回执".into());
        }
        let config = c.lab_provider(id)?.clone();
        let envelope = secrets(c)?
            .get(&secret_id(&config))
            .map_err(err)?
            .map(|s| Sha256::digest(s.as_bytes()).into());
        Ok(Self { config, envelope })
    }
}
impl Default for ServiceForm {
    fn default() -> Self {
        Self {
            config: Connection::new(1, "Ollama", Protocol::Ollama, PRESETS[0].2, ""),
            edit: None,
        }
    }
}
#[derive(Default)]
pub(super) struct ServiceState {
    pub models: Vec<String>,
    pub catalog_epoch: Id,
    pub catalog_owner: Option<(Scope, Id)>,
    pub proofs: Vec<FeatureProof>,
    pub status: String,
    pub refreshed: u64,
    pub account: Option<ChatAccount>,
    pub has_key: bool,
    pub saved_at: Option<u64>,
}
fn catalog_id(id: Id) -> String {
    format!("model-directory-{id}")
}
fn catalog_owner(c: &Core, t: Target) -> Fallible<(Scope, Id)> {
    if c.b.scope_private(scope(t)) {
        return Err("项目身份已变动".into());
    }
    Ok((
        scope(t),
        c.b.env(t.environment).ok_or("项目环境已关闭")?.revision,
    ))
}
fn save_catalog(c: &Core, t: Target, id: Id, models: &[String], stamp: u64) -> Fallible {
    let (_, revision) = catalog_owner(c, t)?;
    let conn = c.lab_provider(id)?;
    let vault = secrets(c)?;
    let slot = catalog_id(id);
    let key = vault.get(&secret_id(conn)).map_err(err)?;
    let directory = ModelDirectory {
        refreshed_ms: stamp,
        models: models.to_vec(),
    };
    let result = directory
        .seal(conn, t, revision, key.as_deref())
        .and_then(|sealed| vault.put(&slot, &sealed).map_err(err));
    if result.is_err() {
        // A failed refresh must not present the preceding list as current.
        let _ = vault.forget(&slot);
    }
    result
}
fn catalog_time(stamp: u64) -> String {
    let Ok(utc) = time::OffsetDateTime::from_unix_timestamp((stamp / 1000) as i64) else {
        return "时间未知".into();
    };
    let (d, zone) = match time::UtcOffset::current_local_offset() {
        Ok(zone) => (utc.to_offset(zone), ""),
        Err(_) => (utc, " UTC"),
    };
    format!(
        "{}-{:02}-{:02} {:02}:{:02}{zone}",
        d.year(),
        d.month() as u8,
        d.day(),
        d.hour(),
        d.minute()
    )
}
pub(super) struct AccountJob {
    pub handle: tokio::task::JoinHandle<()>,
    key: Key,
    route: Route,
    revision: u64,
    logout: bool,
    serial: Id,
    since: Instant,
}
pub(super) struct ProfileResult {
    key: Key,
    id: Id,
    serial: Id,
    result: Fallible<(ChatAccount, String)>,
}
fn secrets(c: &Core) -> Fallible<LocalSecrets> {
    LocalSecrets::open(&c.root).map_err(err)
}
fn install(c: &Core) -> Fallible<String> {
    zhi_intelligence::chat_host_id_from_hex(&secrets(c)?.host_id().map_err(err)?)
}
fn account(c: &Core, id: Id) -> Fallible<ChatAccount> {
    let conn = c.lab_provider(id)?;
    let encrypted = secrets(c)?
        .get(&secret_id(conn))
        .map_err(err)?
        .ok_or("没有此账号的本机凭据")?;
    let a = ChatAccount::open(&install(c)?, id, &encrypted)?;
    if conn.chatgpt_registration != Some(a.registration()) {
        return Err("该注册不属于当前连接".into());
    }
    Ok(a)
}
fn open_authorization(uri: &str) -> Fallible {
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    if !uri.starts_with("https://auth.openai.com/api/accounts/authorize?") || uri.contains('\0') {
        return Err("官方授权地址无效".into());
    }
    let url = uri.encode_utf16().chain([0]).collect::<Vec<_>>();
    // SAFETY: this is a fixed HTTPS issuer with encoded query fields. No
    // command interpreter, credentials or user-provided scheme is accepted.
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            windows_sys::core::w!("open"),
            url.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if result as usize <= 32 {
        return Err("系统浏览器未打开，已关闭本次登录接收端".into());
    }
    Ok(())
}
impl Core {
    pub(super) fn lab_catalog(&mut self, t: Target, id: Id, models: Vec<String>, status: String) {
        let Ok(owner) = catalog_owner(self, t) else {
            return;
        };
        let stamp = now();
        let result = if models.is_empty() {
            secrets(self).and_then(|vault| vault.forget(&catalog_id(id)).map_err(err))
        } else {
            save_catalog(self, t, id, &models, stamp)
        };
        let epoch = self.ticket();
        let profile = self.lab.profiles.entry(id).or_default();
        profile.models = models;
        profile.catalog_epoch = epoch;
        profile.catalog_owner = Some(owner);
        profile.refreshed = stamp;
        profile.status = match result {
            Ok(()) => status,
            Err(e) => format!("{status}。本机目录更新失败，当前列表仅在本次运行中可用。{e}"),
        };
    }
    pub(super) fn lab_load_profiles(&mut self) {
        if self.b.providers.is_empty() {
            return;
        }
        let Ok(vault) = secrets(self) else { return };
        for provider in &mut self.b.providers {
            let c = &provider.config;
            let state = self.lab.profiles.entry(c.id).or_default();
            state.has_key = vault.get(&secret_id(c)).ok().flatten().is_some();
            if provider.sealed.is_some() {
                state.status = "旧密钥需要在本机重新设置，已暂停调用".into();
            }
        }
    }
    pub(super) fn lab_key(&self, c: &Connection, route: &Route) -> Fallible<Option<Credential>> {
        if c.chatgpt_registration.is_some() {
            if !self.lab.plan_enabled {
                return Err(SUBSCRIPTION_LIMIT.into());
            }
            let a = self
                .lab
                .profiles
                .get(&c.id)
                .and_then(|s| s.account.as_ref())
                .ok_or("请先核对套餐账号并刷新模型")?;
            return a.credential(c, route).map(Some);
        }
        if !self.lab.profiles.get(&c.id).is_some_and(|s| s.has_key) {
            return if c.is_local() {
                Ok(None)
            } else {
                Err("此连接还没有本机 API 密钥".into())
            };
        }
        let encrypted = secrets(self)?
            .get(&secret_id(c))
            .map_err(err)?
            .ok_or("未找到此连接的本机密钥")?;
        Credential::open(c, &encrypted).map(Some)
    }
    pub(super) fn lab_candidate<'a>(&'a self, c: &'a Connection, r: &'a Route) -> Candidate<'a> {
        let state = self.lab.profiles.get(&c.id);
        Candidate {
            connection: c,
            route: r,
            authorized: if c.chatgpt_registration.is_some() {
                self.lab.plan_enabled
                    && state
                        .and_then(|s| s.account.as_ref())
                        .is_some_and(ChatAccount::can_infer)
            } else {
                c.is_local() || state.is_some_and(|s| s.has_key)
            },
            available: !self.lab.login.contains_key(&c.id),
            proofs: state.map_or(&[], |s| s.proofs.as_slice()),
        }
    }
    pub(super) fn lab_provider_event(&mut self, e: &AiEvent) -> bool {
        if let Some(load) = self.lab.discovery.get(&e.id) {
            if load.provider != e.connection || load.target != e.target || !e.discovery {
                return false;
            }
            if !e.state.is_terminal() {
                return true;
            }
            let Some(load) = self.lab.discovery.remove(&e.id) else {
                return true;
            };
            if e.state == AiState::Completed {
                self.lab_catalog(
                    load.target,
                    load.provider,
                    e.models.clone(),
                    format!(
                        "已发现 {} 个模型 · {} ms",
                        e.models.len(),
                        load.started.elapsed().as_millis()
                    ),
                );
            } else {
                let s = self.lab.profiles.entry(load.provider).or_default();
                s.status = e.error.clone().unwrap_or_else(|| e.state.label().into());
            }
            return true;
        }
        if self.lab.tests.contains_key(&e.id) {
            if !e.state.is_terminal() {
                return true;
            }
            let Some(test) = self.lab.tests.remove(&e.id) else {
                return true;
            };
            let s = self.lab.profiles.entry(test.provider).or_default();
            match test.pending.verify(e) {
                Ok(proof) => {
                    let feature = proof.capability();
                    s.proofs.retain(|p| p.capability() != feature);
                    s.proofs.push(proof);
                    s.status = format!(
                        "{}测试通过 · {} ms",
                        support(feature),
                        test.started.elapsed().as_millis()
                    );
                }
                Err(error) => s.status = e.error.clone().unwrap_or(error),
            }
            return true;
        }
        false
    }
    fn lab_plan_route(&self, k: Key) -> Fallible<Route> {
        let c = Connection::new(
            1,
            "ChatGPT",
            Protocol::Responses,
            Protocol::Responses.default_base(),
            "",
        );
        self.lab_route(k.target, &c)
    }
    fn lab_profile_job(&mut self, key: Key, id: Id, new_login: bool, logout: bool) -> Fallible {
        if !self.lab.plan_enabled && (!logout || new_login) {
            return Err(SUBSCRIPTION_LIMIT.into());
        }
        if self.lab.login.contains_key(&id) {
            return Err("本次账号操作仍在进行".into());
        }
        let route = if logout && !self.lab.plan_enabled {
            Route::Blocked
        } else if logout {
            self.lab_plan_route(key).unwrap_or(Route::Blocked)
        } else {
            self.lab_plan_route(key)?
        };
        let existing = self.b.providers.iter().any(|p| p.config.id == id);
        if existing && self.lab_provider(id)?.chatgpt_registration.is_none() {
            return Err("普通 API 连接不能用于套餐授权".into());
        }
        if !existing && (!new_login || self.b.providers.len() >= 64) {
            return Err("账号已移除或连接数达到上限".into());
        }
        if new_login && route != Route::Direct {
            return Err("无法确认系统浏览器使用此项目的指定线路，未打开外部授权页".into());
        }
        let revision = self
            .b
            .env(key.target.environment)
            .ok_or("原环境已关闭")?
            .revision;
        let mut old = self.lab.profiles.entry(id).or_default().account.take();
        if existing && old.is_none() {
            old = Some(account(self, id)?)
        }
        let login = if new_login {
            let started = ChatLogin::begin(&install(self)?, id, old.as_ref(), &route)?;
            open_authorization(started.authorization_url())?;
            Some(started)
        } else {
            None
        };
        if let Some(previous) = old.as_mut()
            && (logout || (!new_login && previous.needs_refresh()))
        {
            let snapshot = previous.seal_registration_only()?;
            secrets(self)?
                .put(&format!("chatgpt-{id}"), &snapshot)
                .map_err(err)?;
            let state = self.lab.profiles.entry(id).or_default();
            state.has_key = false;
            state.proofs.clear();
            state.models.clear();
            state.status = if logout {
                "本机已退出，远程撤销待核对".into()
            } else {
                "正在换发授权，若中断请重新登录".into()
            };
        }
        self.lab_revoke_provider(id);
        let tx = self.lab.inbox.tx.clone();
        let serial = self.ticket();
        let destination = route.clone();
        let handle = self.tasks.spawn(async move {
            let result = async {
                let mut a = match login {
                    Some(login) => login.complete(&destination).await?,
                    None => old.take().ok_or("此注册没有登录记录")?,
                };
                if logout {
                    // Local authority was removed before the cleanup request.
                    let outcome = a.sign_out(&mut Research::default(), &destination).await;
                    let text = match outcome {
                        zhi_intelligence::Logout::Confirmed => "已退出，远程会话已吊销",
                        zhi_intelligence::Logout::LocalOnly => "本机已退出，远程撤销未获确认",
                        zhi_intelligence::Logout::AlreadySignedOut => "本机此前已退出",
                    };
                    return Ok((a, text.to_owned()));
                }
                if !new_login && a.needs_refresh() {
                    a.refresh(&destination, &mut Research::default()).await?;
                }
                let status = if a.can_infer() {
                    match a.refresh_models(&destination).await {
                        Ok(list) => format!("套餐账号已核验 · 可见模型 {}", list.len()),
                        Err(e) => e,
                    }
                } else {
                    "仅完成身份确认，未获得套餐调用权限".into()
                };
                Ok((a, status))
            }
            .await;
            let _ = tx.send(Mail::Profile(ProfileResult {
                key,
                id,
                serial,
                result,
            }));
        });
        self.lab.login.insert(
            id,
            AccountJob {
                handle,
                key,
                route,
                revision,
                logout,
                serial,
                since: Instant::now(),
            },
        );
        self.lab.msg(
            key,
            if logout {
                "正在撤销此账号的会话"
            } else if new_login {
                "请在系统浏览器完成官方授权"
            } else {
                "正在核对套餐与模型"
            },
            Tone::Accent,
        );
        Ok(())
    }
    pub(super) fn lab_profile_result(&mut self, r: ProfileResult) {
        if !self
            .lab
            .login
            .get(&r.id)
            .is_some_and(|j| j.serial == r.serial)
        {
            return;
        }
        let Some(job) = self.lab.login.remove(&r.id) else {
            return;
        };
        if job.key != r.key
            || self.b.scope_private(r.key.scope())
            || self
                .b
                .env(r.key.target.environment)
                .is_none_or(|e| e.revision != job.revision)
            || (!job.logout && self.lab_plan_route(r.key).as_ref() != Ok(&job.route))
        {
            self.lab.msg(
                r.key,
                "账号操作的项目或线路已经变化，不采用本次回执",
                Tone::Warn,
            );
            return;
        }
        match r.result {
            Err(e) => self.lab.msg(r.key, e, Tone::Bad),
            Ok((account, message)) => {
                let id = r.id;
                let registration = account.registration();
                if account.id() != id {
                    self.lab
                        .msg(r.key, "账号与原连接不符，未更新本机授权", Tone::Bad);
                    return;
                }
                if let Some(p) = self.b.providers.iter().find(|p| p.config.id == id)
                    && p.config.chatgpt_registration.as_ref() != Some(&registration)
                {
                    self.lab.msg(r.key, "此连接已改变，未替换授权", Tone::Warn);
                    return;
                }
                if !job.logout {
                    let stored = account.seal().and_then(|sealed| {
                        secrets(self)?
                            .put(&format!("chatgpt-{id}"), &sealed)
                            .map_err(err)
                    });
                    if let Err(e) = stored {
                        self.lab
                            .msg(r.key, format!("账号密文保存失败，尚未启用。{e}"), Tone::Bad);
                        return;
                    }
                }
                if !self.b.providers.iter().any(|p| p.config.id == id) {
                    let mut config = Connection::new(
                        id,
                        account.label(),
                        Protocol::Responses,
                        Protocol::Responses.default_base(),
                        "",
                    );
                    config.chatgpt_registration = Some(registration);
                    self.b.providers.push(Provider {
                        config,
                        sealed: None,
                    });
                }
                let owner = catalog_owner(self, r.key.target).ok();
                let epoch = self.ticket();
                let s = self.lab.profiles.entry(id).or_default();
                s.has_key = account.signed_in();
                s.models = account.models().iter().map(|m| m.slug.clone()).collect();
                s.catalog_epoch = epoch;
                s.catalog_owner = owner;
                s.status = message.clone();
                s.proofs.clear();
                s.refreshed = now();
                s.account = Some(account);
                self.lab.msg(r.key, message, Tone::Accent);
                self.changed();
                self.lab.profiles.entry(id).or_default().saved_at = Some(self.version);
            }
        }
    }
    pub(super) fn lab_check_accounts(&mut self) {
        let obsolete = self
            .lab
            .login
            .iter()
            .filter(|(_, job)| {
                job.since.elapsed() > Duration::from_secs(225)
                    || self
                        .b
                        .env(job.key.target.environment)
                        .is_none_or(|e| e.revision != job.revision)
                    || job.route != Route::Blocked
                        && self.lab_plan_route(job.key).as_ref() != Ok(&job.route)
            })
            .map(|(&id, _)| id)
            .collect::<Vec<_>>();
        for id in obsolete {
            if let Some(job) = self.lab.login.remove(&id) {
                job.handle.abort();
                self.lab
                    .msg(job.key, "授权已过期或线路变化，未继续", Tone::Warn);
                self.repaint();
            }
        }
    }
    pub(super) fn lab_cancel_workspace_accounts(&mut self, workspace: Id) {
        self.lab.login.retain(|_, j| {
            if j.key.target.workspace == workspace {
                j.handle.abort();
                false
            } else {
                true
            }
        });
    }
    pub(super) fn lab_pause_accounts(&mut self) {
        for (id, j) in self.lab.login.drain() {
            j.handle.abort();
            if let Some(state) = self.lab.profiles.get_mut(&id) {
                state.status = if j.logout {
                    "本机已退出，远程撤销结果待核对"
                } else {
                    "已中断本次授权，请重新核对账号"
                }
                .into();
            }
        }
    }
    pub(super) fn lab_cancel_env_accounts(&mut self, environment: Id) {
        let obsolete = self
            .lab
            .login
            .iter()
            .filter_map(|(&id, j)| (j.key.target.environment == environment).then_some(id))
            .collect::<Vec<_>>();
        for id in obsolete {
            if let Some(job) = self.lab.login.remove(&id) {
                job.handle.abort();
                self.lab.msg(
                    job.key,
                    if job.logout {
                        "本机已退出，远程会话撤销结果待核对"
                    } else {
                        "线路已变化，已停止本次授权"
                    },
                    Tone::Warn,
                );
            }
        }
    }
}

impl Shell {
    pub(super) fn lab_choose_default(&mut self, c: &mut Core, k: Key) {
        let draft = c.lab.draft(k);
        if !draft.recipients.is_empty()
            || !draft.recipients_locked.is_empty()
            || draft.explicit_recipient
        {
            return;
        }
        let action = draft.action;
        let has_image = draft.papers.iter().any(|p| p.item.kind == Kind::Image);
        let config = &c.lab.config;
        let template = action.and_then(|i| config.actions.get(i));
        let mut requires = Vec::new();
        if template.is_some_and(|t| t.provider_search) {
            requires.push(Capability::ProviderSearch);
        }
        if template.is_some_and(|t| t.output == Output::Json) {
            requires.push(Capability::Json);
        }
        if template.is_some_and(|t| t.scope == zhi_intelligence::DataScope::Image) || has_image {
            requires.push(Capability::Vision);
        }
        let pref = Preferences {
            workspace_action: action.and_then(|i| {
                config
                    .scoped_action
                    .get(&format!("{}/{}", k.target.workspace, i))
                    .copied()
            }),
            action: action.and_then(|i| config.per_action.get(&i).copied()),
            workspace: c.b.preferred.get(&k.target.workspace).copied(),
            personal: config.personal,
            selected: template.and_then(|t| t.connection),
        };
        let candidates =
            c.b.providers
                .iter()
                .filter_map(|p| Some((&p.config, c.lab_route(k.target, &p.config).ok()?)))
                .collect::<Vec<_>>();
        let choices = candidates
            .iter()
            .map(|(cfg, r)| c.lab_candidate(cfg, r))
            .collect::<Vec<_>>();
        if let Ok(s) = pref.select(&c.research, k.target, &choices, None, false, &requires) {
            c.lab.draft(k).recipients.push(s.id);
        }
    }
    fn lab_confirm_service(&self, c: &Core, id: Id) -> Fallible {
        let current = ServiceGuard::read(c, id)?;
        if self.lab_ui.service_guard.as_ref() != Some(&current) {
            return Err("连接或密钥已在其他窗口更新，请返回后重新核对".into());
        }
        Ok(())
    }
    fn lab_edit_service(
        &mut self,
        config: Connection,
        edit: Option<Id>,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        self.set(Field::Provider, &config.name, w, cx);
        self.set(Field::Endpoint, &config.base, w, cx);
        self.set(Field::Model, &config.model, w, cx);
        self.set(Field::Secret, "", w, cx);
        self.set(Field::Lab(8), config.output_tokens.to_string(), w, cx);
        self.set(Field::Lab(9), config.max_chars.to_string(), w, cx);
        self.set(Field::Lab(10), config.timeout_secs.to_string(), w, cx);
        self.set(
            Field::Lab(11),
            config
                .temperature_milli
                .map_or_else(String::new, |v| (v as f64 / 1000.).to_string()),
            w,
            cx,
        );
        self.lab_ui.form = ServiceForm { config, edit };
        self.lab_go(Section::EditService);
    }
    fn lab_save_service(&mut self, c: &mut Core, k: Key, w: &mut Window, cx: &mut Cx) -> Fallible {
        if self.lab_ui.section != Section::EditService {
            return Err("请先打开连接设置".into());
        }
        if let Some(id) = self.lab_ui.form.edit {
            self.lab_confirm_service(c, id)?;
        }
        let mut cfg = self.lab_ui.form.config.clone();
        cfg.name = self.text(Field::Provider, cx).trim().into();
        cfg.model = self.text(Field::Model, cx).trim().into();
        cfg.base = self
            .text(Field::Endpoint, cx)
            .trim()
            .trim_end_matches('/')
            .into();
        cfg.output_tokens = number(&self.text(Field::Lab(8), cx), "输出上限")?;
        cfg.max_chars = number(&self.text(Field::Lab(9), cx), "输入上限")?;
        cfg.timeout_secs = number(&self.text(Field::Lab(10), cx), "连接超时")?;
        let temperature = self.text(Field::Lab(11), cx);
        cfg.temperature_milli = if temperature.trim().is_empty() {
            None
        } else {
            let n = number::<f64>(&temperature, "温度")?;
            if !(0.0..=1.0).contains(&n) {
                return Err("温度范围为 0 至 1".into());
            }
            Some((n * 1000.).round() as u16)
        };
        if self.lab_ui.form.edit.is_none() {
            if c.b.providers.len() >= 64 {
                return Err("已达 64 个连接，请先清理不再使用的项目".into());
            }
            cfg.id = c.b.allocate();
        }
        cfg.validate(cfg.model.is_empty())?;
        let id = cfg.id;
        let old = c.lab_provider(id).ok().cloned();
        if old
            .as_ref()
            .is_some_and(|p| p.chatgpt_registration.is_some())
        {
            return Err("不能用 API 配置覆盖套餐账号".into());
        }
        if self.lab_ui.form.edit.is_some() && old.is_none() {
            return Err("连接已删除，请另建连接".into());
        }
        let changed = old
            .as_ref()
            .is_some_and(|p| p.base != cfg.base || p.protocol != cfg.protocol);
        let key = self.text(Field::Secret, cx);
        let supplied = !key.is_empty();
        let has_key = if supplied {
            let credential = Credential::new(&cfg, key)?;
            let sealed = credential.seal()?;
            let vault = secrets(c)?;
            vault.forget(&catalog_id(id)).map_err(err)?;
            vault.put(&secret_id(&cfg), &sealed).map_err(err)?;
            true
        } else if !cfg.is_local() {
            if changed {
                return Err("端点或协议已改变，请提供该接收方的独立密钥".into());
            }
            c.lab_key(&cfg, &Route::Direct)?
                .ok_or("请填写个人 API 密钥")?;
            true
        } else {
            if changed {
                let vault = secrets(c)?;
                vault.forget(&catalog_id(id)).map_err(err)?;
                vault.forget(&secret_id(&cfg)).map_err(err)?
            }
            !changed && c.lab.profiles.get(&id).is_some_and(|s| s.has_key)
        };
        self.set(Field::Secret, "", w, cx);
        c.lab_revoke_provider(id);
        let state = c.lab.profiles.entry(id).or_default();
        if changed || supplied {
            state.models.clear();
            state.catalog_epoch = 0;
            state.catalog_owner = None;
            state.refreshed = 0;
        }
        state.has_key = has_key;
        state.proofs.clear();
        state.status = "尚未测试连接".into();
        if let Some(old) = c.b.providers.iter_mut().find(|p| p.config.id == id) {
            old.config = cfg;
            old.sealed = None;
        } else {
            c.b.providers.push(Provider {
                config: cfg,
                sealed: None,
            });
        }
        if c.lab.draft(k).recipients.is_empty() {
            c.lab.draft(k).recipients.push(id);
        }
        c.changed();
        c.lab.profiles.entry(id).or_default().saved_at = Some(c.version);
        self.lab_reset(
            if self
                .visible_layer()
                .is_some_and(|l| l.what.tool() == Some(Tool::Translate))
            {
                Section::Translate
            } else {
                Section::Home
            },
        );
        self.lab_go(Section::Services);
        self.lab_go(Section::Service(id));
        Ok(())
    }
    pub(super) fn lab_service_action(
        &mut self,
        c: &mut Core,
        k: Key,
        a: P,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        match a {
            P::Edit(id) => {
                self.lab_ui.service_guard = id.map(|n| ServiceGuard::read(c, n)).transpose()?;
                let mut cfg = if let Some(id) = id {
                    c.lab_provider(id)?.clone()
                } else {
                    ServiceForm::default().config
                };
                if id.is_none() {
                    cfg.local_only = true;
                }
                self.lab_edit_service(cfg, id, w, cx);
            }
            P::Preset(i) => {
                self.lab_ui.service_guard = None;
                let (name, proto, base, model) = *PRESETS.get(i).ok_or("没有此服务预设")?;
                let mut cfg = Connection::new(1, name, proto, base, model);
                cfg.local_only = cfg.is_local();
                cfg.stream_usage = matches!(proto, Protocol::Chat) && name != "自定义";
                self.lab_edit_service(cfg, None, w, cx);
            }
            P::Protocol(proto) => {
                self.lab_ui.form.config.protocol = proto;
                self.set(Field::Secret, "", w, cx);
            }
            P::Stream => self.lab_ui.form.config.stream ^= true,
            P::Vision => self.lab_ui.form.config.vision ^= true,
            P::Local => self.lab_ui.form.config.local_only ^= true,
            P::Usage => self.lab_ui.form.config.stream_usage ^= true,
            P::Save => self.lab_save_service(c, k, w, cx)?,
            P::Select(id) | P::Toggle(id) => {
                if !c.lab.plan_enabled && c.lab_provider(id)?.chatgpt_registration.is_some() {
                    return Err(SUBSCRIPTION_LIMIT.into());
                }
                if self
                    .visible_layer()
                    .is_some_and(|l| l.what.tool() == Some(Tool::Translate))
                {
                    self.lab_translate_action(
                        c,
                        k,
                        translate::TranslateAction::Provider(id),
                        w,
                        cx,
                    )?;
                    self.lab_reset(Section::Translate);
                    return Ok(());
                }
                let cfg = c.lab_provider(id)?;
                cfg.validate(false)?;
                c.lab_route(k.target, cfg)?;
                c.lab.draft(k).explicit_recipient = true;
                let selected = &mut c.lab.draft(k).recipients;
                if matches!(a, P::Select(_)) {
                    *selected = vec![id];
                    self.lab_reset(Section::Home);
                } else if selected.contains(&id) {
                    selected.retain(|i| *i != id);
                } else if selected.len() >= 6 {
                    return Err("一轮最多比较六个模型".into());
                } else {
                    selected.push(id);
                }
            }
            P::Default(id, rank) => {
                if !c.lab.plan_enabled && c.lab_provider(id)?.chatgpt_registration.is_some() {
                    return Err(SUBSCRIPTION_LIMIT.into());
                }
                c.lab_provider(id)?.validate(false)?;
                match rank {
                    0 => c.lab.config.personal = Some(id),
                    1 => {
                        c.b.preferred.insert(k.target.workspace, id);
                    }
                    2 | 3 => {
                        let action = c.lab.draft(k).action.ok_or("请先选择一个研究动作")?;
                        if rank == 2 {
                            c.lab.config.per_action.insert(action, id);
                        } else {
                            c.lab
                                .config
                                .scoped_action
                                .insert(format!("{}/{}", k.target.workspace, action), id);
                        }
                    }
                    _ => return Err("指定范围无效".into()),
                }
                c.lab_persist()?;
                c.lab
                    .msg(k, "默认模型已保存，现有会话保持原选择", Tone::Good);
            }
            P::Discover(id) => {
                if c.lab.discovery.values().any(|q| q.provider == id) {
                    return Err("模型列表正在刷新".into());
                }
                let conn = c.lab_provider(id)?.clone();
                if conn.chatgpt_registration.is_some() {
                    c.lab_profile_job(k, id, false, false)?;
                } else {
                    let r = c.lab_route(k.target, &conn)?;
                    let credential = c.lab_key(&conn, &r)?;
                    let req = c
                        .research
                        .discover(&conn, k.target, &r, credential.as_ref())?;
                    c.lab.discovery.insert(
                        req,
                        Discovery {
                            provider: id,
                            target: k.target,
                            started: Instant::now(),
                        },
                    );
                    c.lab.profiles.entry(id).or_default().status =
                        "正在读取模型列表，未发送页面资料".into();
                }
            }
            P::RestoreCatalog(id) | P::ForgetCatalog(id) => {
                if c.lab.discovery.values().any(|q| q.provider == id) {
                    return Err("请先等待本次目录刷新完成".into());
                }
                let owner = catalog_owner(c, k.target)?;
                let conn = c.lab_provider(id)?;
                if conn.chatgpt_registration.is_some() {
                    return Err("套餐模型由账号服务动态确认".into());
                }
                let vault = secrets(c)?;
                let slot = catalog_id(id);
                let directory = if matches!(a, P::RestoreCatalog(_)) {
                    let sealed = vault
                        .get(&slot)
                        .map_err(err)?
                        .ok_or("还没有本机模型目录，请先刷新")?;
                    let key = vault.get(&secret_id(conn)).map_err(err)?;
                    Some(ModelDirectory::open(
                        conn,
                        k.target,
                        owner.1,
                        key.as_deref(),
                        &sealed,
                    )?)
                } else {
                    vault.forget(&slot).map_err(err)?;
                    None
                };
                let epoch = c.ticket();
                let p = c.lab.profiles.entry(id).or_default();
                p.catalog_epoch = epoch;
                p.catalog_owner = Some(owner);
                if let Some(d) = directory {
                    p.refreshed = d.refreshed_ms;
                    p.models = d.models;
                    p.status = "已读取本机目录。模型是否可用仍需测试，没有发起联网请求".into();
                } else {
                    p.models.clear();
                    p.refreshed = 0;
                    p.status = "已清除此连接的目录缓存，连接和所选模型保持不变".into();
                }
            }
            P::Test(id, cap) => {
                let cfg = c.lab_provider(id)?.clone();
                let route = c.lab_route(k.target, &cfg)?;
                let probe = if cap == Capability::Vision {
                    let image = c
                        .lab
                        .draft(k)
                        .papers
                        .iter()
                        .find(|m| m.item.kind == Kind::Image)
                        .ok_or("请先在资料中选择测试截图，预览并遮挡私人内容")?;
                    let bytes = image.item.image_bytes().ok_or("截图已失效")?.to_vec();
                    let image_id = image.item.id;
                    c.research.vision_probe(
                        &cfg,
                        k.target,
                        &route,
                        image_id,
                        bytes,
                        &self.text(Field::Lab(7), cx),
                    )?
                } else {
                    c.research.probe(&cfg, k.target, &route, cap)?
                };
                let ready = Prepared {
                    id: c.ticket(),
                    key: k,
                    plan: Plan::Test(id, Box::new(probe)),
                    budget: None,
                    stamps: vec![],
                    action_name: format!("测试{}能力", support(cap)),
                    translation: None,
                    destination: Destination::Conversation,
                };
                self.lab_preview(c, ready);
            }
            P::Model(id, index, epoch) => {
                let owner = catalog_owner(c, k.target)?;
                let name = c
                    .lab
                    .profiles
                    .get(&id)
                    .filter(|s| s.catalog_epoch == epoch && s.catalog_owner == Some(owner))
                    .and_then(|s| s.models.get(index))
                    .cloned()
                    .ok_or("模型列表已变化")?;
                let provider =
                    c.b.providers
                        .iter_mut()
                        .find(|p| p.config.id == id)
                        .ok_or("连接已移除")?;
                let mut next = provider.config.clone();
                next.model = name;
                next.validate(false)?;
                if next != provider.config {
                    provider.config = next;
                    c.lab_revoke_provider(id);
                    c.lab.profiles.entry(id).or_default().proofs.clear();
                }
                c.changed();
                c.lab
                    .msg(k, "已选模型。现有会话更换接收方前需预览", Tone::Good);
            }
            P::Remove(id) => {
                if self.lab_ui.section != Section::ConfirmRemove(id) {
                    return Err("请先核对移除范围".into());
                }
                self.lab_confirm_service(c, id)?;
                let cfg = c.lab_provider(id)?;
                if cfg.chatgpt_registration.is_some() {
                    return Err("套餐账号请先退出并保留注册".into());
                }
                let vault = secrets(c)?;
                vault.forget(&catalog_id(id)).map_err(err)?;
                vault.forget(&secret_id(cfg)).map_err(err)?;
                c.lab_revoke_provider(id);
                c.b.providers.retain(|p| p.config.id != id);
                c.b.preferred.retain(|_, v| *v != id);
                c.lab.config.per_action.retain(|_, v| *v != id);
                c.lab.config.scoped_action.retain(|_, v| *v != id);
                if c.lab.config.personal == Some(id) {
                    c.lab.config.personal = None;
                }
                c.lab.profiles.remove(&id);
                for d in c.lab.drafts.values_mut() {
                    d.recipients.retain(|v| *v != id);
                }
                c.lab_persist()?;
                self.lab_reset(Section::Home);
                self.lab_go(Section::Services);
            }
            P::ForgetKey(id) => {
                if self.lab_ui.section != Section::ForgetKey(id) {
                    return Err("请先确认移除密钥的范围".into());
                }
                self.lab_confirm_service(c, id)?;
                let conn = c.lab_provider(id)?;
                if conn.chatgpt_registration.is_some() {
                    return Err("套餐账号需单独退出".into());
                }
                let vault = secrets(c)?;
                vault.forget(&catalog_id(id)).map_err(err)?;
                vault.forget(&secret_id(conn)).map_err(err)?;
                c.lab_revoke_provider(id);
                c.lab.profiles.insert(
                    id,
                    ServiceState {
                        status: "已停止本机调用并移除个人密钥。服务端密钥仍需在提供方管理".into(),
                        ..ServiceState::default()
                    },
                );
                self.set(Field::Secret, "", w, cx);
                self.lab_back(c, w, cx);
            }
            P::Site(_)
            | P::PairSite(_)
            | P::SiteOpen(..)
            | P::SiteEdit(_)
            | P::SiteSave
            | P::SiteRemove(..) => self.lab_website_action(c, k, a, w, cx)?,
            P::AllowPlan(allow) => {
                if self.lab_ui.section != Section::Subscription
                    || c.b.private(k.target.tab)
                    || c.b.resolve(k.target)?.transient.is_some()
                {
                    return Err("请在普通页面的个人套餐面板确认".into());
                }
                if !allow && !c.lab.login.is_empty() {
                    return Err("请先停止登录或等候账号操作结束".into());
                }
                c.lab.plan_enabled = allow;
                if !allow {
                    for state in c.lab.profiles.values_mut() {
                        state.account = None;
                    }
                }
                c.repaint();
            }
            P::Authorize(id) => {
                if !c.lab.plan_enabled
                    || c.b.private(k.target.tab)
                    || c.b.resolve(k.target)?.transient.is_some()
                {
                    return Err(SUBSCRIPTION_LIMIT.into());
                }
                let id = id.unwrap_or_else(|| c.b.allocate());
                c.lab_profile_job(k, id, true, false)?;
            }
            P::Logout(id) => {
                if self.lab_ui.section != Section::ConfirmLogout(id) {
                    return Err("请先核对账号".into());
                }
                self.lab_confirm_service(c, id)?;
                c.lab_profile_job(k, id, false, true)?;
                self.lab_reset(Section::Services);
            }
            P::CancelLogin(id) => {
                if c.lab
                    .login
                    .get(&id)
                    .is_some_and(|job| job.key != k || job.logout)
                {
                    return Err("该账号操作属于其他项目或正在撤销".into());
                }
                if let Some(job) = c.lab.login.remove(&id) {
                    job.handle.abort();
                    c.lab.msg(k, "已停止本次授权，不会自动重试", Tone::Warn);
                }
            }
        }
        Ok(())
    }
}

impl Shell {
    pub(super) fn lab_services(&self, c: &Core, k: Key, page: Section, m: &mut Panel, cx: &Cx) {
        let recipients = c
            .lab
            .drafts
            .get(&k)
            .map(|d| d.recipients.as_slice())
            .unwrap_or(&[]);
        match page {
            Section::Services => {
                m.title = "连接与模型".into();
                let translating = self
                    .visible_layer()
                    .is_some_and(|l| l.what.tool() == Some(Tool::Translate));
                if !c.b.providers.is_empty() {
                    m.section("已保存");
                    for p in &c.b.providers {
                        let a = &p.config;
                        let checked = if translating {
                            c.lab.translation.selected(k) == Some(a.id)
                        } else {
                            recipients.contains(&a.id)
                        };
                        m.button(
                            if checked { "✓" } else { "◇" },
                            short(&a.name, 24),
                            if !c.lab.plan_enabled && a.chatgpt_registration.is_some() {
                                "本次未启用".into()
                            } else if a.model.is_empty() {
                                "选择模型".into()
                            } else {
                                short(&a.model, 16)
                            },
                            cmd(A::Go(Section::Service(a.id))),
                        );
                        if !c.lab.plan_enabled && a.chatgpt_registration.is_some() {
                            continue;
                        }
                        if translating && !a.model.is_empty() {
                            m.key("用于本次翻译", service(P::Select(a.id)));
                        } else if !a.model.is_empty() {
                            m.keys([
                                (
                                    "本次使用",
                                    service(P::Select(a.id)),
                                    checked && recipients.len() == 1,
                                ),
                                (
                                    if checked {
                                        "移出比较"
                                    } else {
                                        "加入比较"
                                    },
                                    service(P::Toggle(a.id)),
                                    checked,
                                ),
                            ]);
                        }
                    }
                    m.key(
                        if translating {
                            "返回翻译"
                        } else {
                            "返回本次研究"
                        },
                        cmd(A::Overview),
                    );
                    m.line();
                }
                for (&id, job) in &c.lab.login {
                    if job.key == k {
                        if job.logout {
                            m.status("本机已退出，正在等待远程撤销结果", Tone::Subtle)
                        } else {
                            m.button("◌", "正在核验账号", "停止", service(P::CancelLogin(id)))
                        }
                    }
                }
                m.button(
                    "◇",
                    "使用已有订阅",
                    if c.lab.plan_enabled {
                        "ChatGPT · 本机"
                    } else {
                        "核对登录与授权"
                    },
                    cmd(A::Go(Section::Subscription)),
                );
                m.section("本机模型");
                m.keys([
                    ("Ollama", service(P::Preset(0)), false),
                    ("LM Studio", service(P::Preset(1)), false),
                ]);
                m.label("只连接你指定的本机端点，不随浏览器启动模型。");
                m.key("本机资源和可选模型包", packages::open());
                m.section("个人 API");
                m.chips(
                    PRESETS
                        .iter()
                        .enumerate()
                        .skip(2)
                        .map(|(i, (name, ..))| (name.to_string(), service(P::Preset(i)), false))
                        .collect(),
                    3,
                );
                m.line();
                m.button(
                    "↗",
                    "添加 AI 网页",
                    "使用网站账号",
                    cmd(A::Go(Section::Websites)),
                );
                if self.portal.active {
                    m.explain("连接 Agent 需要在主窗口选中目标网页，再从工具栏打开 Agent 授权。此窗口的草稿会保留。", Tone::Subtle);
                } else {
                    m.button("◎", "连接 Agent", "独立授权", Intent::Tool(Tool::Agent));
                }
                m.key(
                    if translating {
                        "暂时跳过 · 返回翻译"
                    } else {
                        "暂时跳过 · 本地整理"
                    },
                    cmd(A::Overview),
                );
            }
            Section::EditService => {
                let f = &self.lab_ui.form;
                m.title = if f.edit.is_some() {
                    "编辑连接"
                } else {
                    "添加连接"
                }
                .into();
                m.input(Field::Provider);
                m.chips(
                    [
                        Protocol::Ollama,
                        Protocol::Chat,
                        Protocol::Responses,
                        Protocol::Anthropic,
                        Protocol::Gemini,
                    ]
                    .iter()
                    .map(|&p| {
                        (
                            (if p == Protocol::Chat {
                                "Chat"
                            } else {
                                p.label()
                            })
                            .into(),
                            service(P::Protocol(p)),
                            p == f.config.protocol,
                        )
                    })
                    .collect(),
                    3,
                );
                m.label("服务地址 · 远程地址必须使用 HTTPS");
                m.input(Field::Endpoint);
                let mut check = f.config.clone();
                check.base = self.text(Field::Endpoint, cx).trim().into();
                if let Ok(host) = check.host() {
                    m.status(format!("实际接收方  {host}"), Tone::Accent)
                }
                m.label("模型可留空，保存后按需读取服务目录");
                m.input(Field::Model);
                m.label(if f.edit.is_some() {
                    "新密钥 · 留空沿用原地址的密钥"
                } else {
                    "个人 API 密钥 · 本机运行可留空"
                });
                m.input(Field::Secret);
                m.action("仅在本机保存", service(P::Save));
                m.explain(
                    "使用当前 Windows 用户加密保护。只保存设置，不发送页面、问题或连接测试。",
                    Tone::Subtle,
                );
                m.section("请求选项");
                m.toggle("限本机处理", f.config.local_only, service(P::Local));
                m.toggle("流式回复", f.config.stream, service(P::Stream));
                m.toggle("允许测试图片能力", f.config.vision, service(P::Vision));
                if f.config.protocol == Protocol::Chat {
                    m.toggle("服务支持流式用量", f.config.stream_usage, service(P::Usage));
                }
                for (index, name) in [
                    (8, "输出上限 · 令牌"),
                    (9, "输入上限 · 字符"),
                    (10, "超时 · 秒"),
                    (11, "温度 · 留空交给模型"),
                ] {
                    m.label(name);
                    m.input(Field::Lab(index));
                }
            }
            Section::Service(id) => {
                let Ok(a) = c.lab_provider(id) else {
                    m.status("此连接已移除", Tone::Warn);
                    return;
                };
                let acc = a.chatgpt_registration.is_some();
                let state = c.lab.profiles.get(&id);
                m.title = short(&a.name, 28);
                m.status(
                    a.host().unwrap_or_else(|_| "服务地址无效".into()),
                    Tone::Accent,
                );
                m.label(format!(
                    "{}  ·  {}",
                    a.protocol.label(),
                    if acc {
                        "套餐授权"
                    } else if a.is_local() {
                        "本机服务"
                    } else {
                        "个人 API"
                    }
                ));
                if !a.model.is_empty() {
                    m.paragraph(format!("当前模型  {}", a.model));
                }
                if let Some(s) = state
                    && !s.status.is_empty()
                {
                    m.explain(&s.status, Tone::Subtle)
                }
                if acc && c.lab.plan_enabled {
                    if let Some(account) = state.and_then(|v| v.account.as_ref()) {
                        let validity = account.remaining_seconds().unwrap_or(0);
                        let state = if !account.signed_in() {
                            "已退出"
                        } else if account.needs_refresh() {
                            "需要刷新登录"
                        } else if account.can_infer() {
                            "具备套餐授权"
                        } else {
                            "已登录但没有套餐调用权限"
                        };
                        m.status(
                            format!("{state} · 授权剩余 {} 分钟", validity / 60),
                            Tone::Accent,
                        );
                    } else {
                        m.label("请刷新模型列表以核对本机账号");
                    }
                    m.explain("刷新模型列表会在需要时刷新授权。剩余额度未知，完成请求后可查看服务实际返回的用量。",Tone::Subtle);
                }
                if acc && !c.lab.plan_enabled {
                    m.explain(SUBSCRIPTION_LIMIT, Tone::Warn);
                    m.key("查看可用方式", cmd(A::Go(Section::Subscription)));
                    if c.lab.login.contains_key(&id) {
                        m.status("正在清理本机会话", Tone::Subtle);
                    } else {
                        m.danger(
                            "清除此账号的本机会话",
                            cmd(A::Go(Section::ConfirmLogout(id))),
                        );
                    }
                    return;
                }
                if let Some(version) = state.and_then(|s| s.saved_at) {
                    if c.durable >= version {
                        m.status("连接设置已保存到本机", Tone::Good);
                    } else {
                        m.status("正在等待本机设置写入确认", Tone::Subtle);
                    }
                }
                if let Some(job) = c.lab.login.get(&id) {
                    if job.logout || job.key != k {
                        m.status("此账号还有操作等待回执", Tone::Subtle);
                    } else {
                        m.key("停止账号操作", service(P::CancelLogin(id)));
                    }
                } else if let Some((&req, _)) =
                    c.lab.discovery.iter().find(|(_, d)| d.provider == id)
                {
                    m.key("取消读取列表", cmd(A::Cancel(req)));
                } else {
                    m.keys([
                        ("刷新模型列表", service(P::Discover(id)), false),
                        (
                            if acc { "重新登录" } else { "编辑连接" },
                            service(if acc {
                                P::Authorize(Some(id))
                            } else {
                                P::Edit(Some(id))
                            }),
                            false,
                        ),
                    ]);
                }
                if !a.model.is_empty() {
                    m.action("本次使用", service(P::Select(id)));
                    m.section("能力测试");
                    m.explain(
                        "先预览一条独立测试。用量取决于服务，文字成功不能证明其他能力。",
                        Tone::Subtle,
                    );
                    let route = c.lab_route(k.target, a).unwrap_or(Route::Blocked);
                    let mut capabilities = vec![
                        Capability::Text,
                        Capability::Usage,
                        Capability::Json,
                        Capability::LongContext,
                    ];
                    if !acc {
                        capabilities.push(Capability::ToolCall);
                    }
                    if matches!(a.protocol, Protocol::Responses | Protocol::Gemini)
                        && a.base.trim_end_matches('/') == a.protocol.default_base()
                        && !a.local_only
                    {
                        capabilities.push(Capability::ProviderSearch)
                    }
                    let rows = capabilities
                        .into_iter()
                        .map(|feature| {
                            let ok = state.is_some_and(|s| {
                                s.proofs.iter().any(|p| {
                                    p.capability() == feature
                                        && p.valid(&c.research, a, k.target, &route)
                                })
                            });
                            (
                                format!("{}{}", if ok { "✓ " } else { "" }, support(feature)),
                                service(P::Test(id, feature)),
                                ok,
                            )
                        })
                        .collect();
                    m.chips(rows, 3);
                    m.explain("长文定位使用约 1.7 万字的合成段落，检验三处标记，不能据此推断模型的上下文上限。函数声明测试只核对返回结构，绝不执行工具。",Tone::Subtle);
                    if a.vision {
                        m.label("测试图中的已知文字 · 仅在本机核对");
                        m.input(Field::Lab(7));
                        m.key("预览图片测试", service(P::Test(id, Capability::Vision)));
                    }
                    m.section("新会话默认选择");
                    m.keys([
                        (
                            "个人",
                            service(P::Default(id, 0)),
                            c.lab.config.personal == Some(id),
                        ),
                        (
                            "本工作区",
                            service(P::Default(id, 1)),
                            c.b.preferred.get(&k.target.workspace) == Some(&id),
                        ),
                    ]);
                    if c.lab.drafts.get(&k).is_some_and(|d| d.action.is_some()) {
                        m.keys([
                            ("此动作", service(P::Default(id, 2)), false),
                            ("本区此动作", service(P::Default(id, 3)), false),
                        ]);
                    }
                }
                if !acc {
                    m.section("本机目录");
                    m.explain("此连接只保留最近一份加密模型目录。本机读取须匹配账号、项目与线路。不会恢复任何测试权限。",Tone::Subtle);
                    m.keys([
                        ("读取本机目录", service(P::RestoreCatalog(id)), false),
                        ("清除此连接目录", service(P::ForgetCatalog(id)), false),
                    ]);
                }
                if let Some(state) = state
                    && state.catalog_owner.is_some()
                    && state.catalog_owner == catalog_owner(c, k.target).ok()
                    && !state.models.is_empty()
                {
                    m.section("选择模型");
                    m.label(format!("最近获取  {}", catalog_time(state.refreshed)));
                    for (i, model) in state.models.iter().enumerate() {
                        let label = state
                            .account
                            .as_ref()
                            .and_then(|a| a.models().iter().find(|m| m.slug == *model))
                            .map_or(model.as_str(), |m| m.display_name.as_str());
                        m.button(
                            if model == &a.model { "✓" } else { "·" },
                            label,
                            "",
                            service(P::Model(id, i, state.catalog_epoch)),
                        );
                    }
                }
                m.line();
                if acc {
                    m.danger("退出此套餐账号", cmd(A::Go(Section::ConfirmLogout(id))))
                } else {
                    if state.is_some_and(|s| s.has_key) {
                        m.key("仅移除本机密钥", cmd(A::Go(Section::ForgetKey(id))));
                    }
                    m.danger("移除此连接", cmd(A::Go(Section::ConfirmRemove(id))))
                }
            }
            Section::Subscription => {
                m.title = "使用已有订阅".into();
                m.section("ChatGPT 个人套餐");
                m.explain("登录身份、套餐调用权限、可见模型与实际计费需分别核对。不会读取 Codex、网页 Cookie 或个人 API 密钥。",Tone::Normal);
                if !c.lab.plan_enabled {
                    m.explain("本机自用授权。启用后才能启动 OpenAI 登录、刷新及套餐推理。下一次启动会重新暂停。已保存账号需要单独刷新。",Tone::Subtle);
                    m.explain("登录请求将使用独立的本机标识与本地回调。模型调用消耗所选账号的额度，额度不足不自动切换为付费 API。",Tone::Warn);
                    m.action("允许本次运行使用个人套餐", service(P::AllowPlan(true)));
                    m.key("设置个人 OpenAI API", service(P::Preset(2)));
                } else if let Some((&id, _)) = c.lab.login.iter().find(|(_, j)| j.key == k) {
                    m.key("停止本次登录", service(P::CancelLogin(id)));
                } else {
                    m.explain("在系统浏览器打开 OpenAI 个人授权。仅在使用者明确同意后调用服务，授权资格与剩余额度由服务方决定。",Tone::Warn);
                    m.action("Continue with ChatGPT", service(P::Authorize(None)));
                    m.key("暂停新的套餐调用", service(P::AllowPlan(false)));
                    m.explain(
                        "暂停不会撤回已派发的请求。若需清除令牌，请在相应连接中退出。",
                        Tone::Subtle,
                    );
                }
                m.section("其他会员");
                m.paragraph("Claude 网页会员、Claude Code 与 Messages API 分开授权。网页登录不会自动转为 API 调用权。");
                m.key("选择 AI 网页", cmd(A::Go(Section::Websites)));
            }
            Section::Websites | Section::WebsiteSetup(_) => self.lab_websites(c, k, page, m),
            Section::ForgetKey(id) => {
                m.title = "移除本机密钥".into();
                if let Ok(p) = c.lab_provider(id) {
                    m.paragraph(format!("{} · {}", p.name, p.host().unwrap_or_default()));
                }
                m.explain("停止该连接新请求并清除本机密钥和模型目录。已发送的请求可能仍计费。其他服务和保存的回答不受影响。",Tone::Warn);
                m.key("保留密钥", cmd(A::Back));
                m.danger("确认移除本机密钥", service(P::ForgetKey(id)));
            }
            Section::ConfirmRemove(id) | Section::ConfirmLogout(id) => {
                let remove = matches!(page, Section::ConfirmRemove(_));
                m.title = if remove {
                    "移除连接"
                } else {
                    "退出套餐"
                }
                .into();
                if let Ok(c) = c.lab_provider(id) {
                    m.paragraph(format!("{}  ·  {}", c.name, c.host().unwrap_or_default()));
                }
                m.explain(
                    if remove {
                        "将停止相关请求并清除此连接的本地密钥。已保存的笔记保留。"
                    } else if !c.lab.plan_enabled {
                        "清除本机令牌并保留账号注册。不访问远程服务，提供方的会话可能仍有效。"
                    } else {
                        "停止相关请求，尝试远程吊销本次会话，清除本地令牌并保留安装与账号注册。"
                    },
                    Tone::Warn,
                );
                m.key("保留并返回", cmd(A::Back));
                m.danger(
                    if remove {
                        "确认移除"
                    } else {
                        "确认退出"
                    },
                    service(if remove { P::Remove(id) } else { P::Logout(id) }),
                );
            }
            _ => {}
        }
    }
}
