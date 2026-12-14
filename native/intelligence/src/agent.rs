//! Commands are validated by the browser again immediately before dispatch.
//! Request/session IDs and originating targets are server-owned. Neither a
//! page nor an MCP caller can construct a new grant or reuse an old one.
use crate::{Target, nonce, scrub};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, VecDeque},
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::oneshot;

const STALE: &str = "页面、连接或授权已变化，请重新授权";
const REVIEW: &str = "动作已派发，结果待核对。不会自动重发";
const LIMIT: usize = 4096;
const QUEUE: usize = 64;
const CALL_TIME: Duration = Duration::from_secs(90);
pub(crate) type Shared = Arc<Mutex<Core>>;
type Reply = Result<Value, String>;
pub(crate) type Pending = oneshot::Receiver<Reply>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Client {
    pub id: u64,
    /// One visible application for access. Binding UI actions to this value
    /// prevents a late click or saved options from following a changed goal.
    pub offer: u64,
    /// A self-reported protocol label, never used for identity checks.
    pub name: String,
    /// OS-observed parent image of the verified local bridge.
    pub process: String,
    /// PID of the bridge, not a PID supplied by an agent.
    pub pid: u32,
    /// A claim, not an authenticated instruction. Printed only in the grant UI.
    pub goal: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grant {
    pub client: u64,
    pub lease: u64,
    pub target: Target,
    pub write: bool,
    pub ttl_ms: u32,
}
/// The renderer carries only the coarser write flag. The browser enforces
/// this immutable subset both before queuing and at final dispatch.
#[derive(Clone, Copy, Debug, Default, Serialize, PartialEq, Eq)]
pub struct AgentPolicy {
    pub scroll: bool,
    pub fill: bool,
    pub click: bool,
    pub note: bool,
    pub screenshot: bool,
    pub material: bool,
    pub open: bool,
    pub pair: bool,
    pub navigate: bool,
    pub download: bool,
    pub classify: bool,
    pub organize: bool,
    pub markdown: bool,
}
impl AgentPolicy {
    pub fn interactive() -> Self {
        Self {
            scroll: true,
            fill: true,
            click: true,
            note: true,
            ..Self::default()
        }
    }
    pub fn writes(self) -> bool {
        self.scroll
            || self.fill
            || self.click
            || self.note
            || self.open
            || self.pair
            || self.navigate
            || self.download
            || self.classify
            || self.organize
            || self.markdown
    }
    pub fn custom(self) -> bool {
        self.writes() || self.screenshot || self.material
    }
    fn permits(self, action: &AgentAction) -> bool {
        match action {
            AgentAction::Click { .. } => self.click,
            AgentAction::Fill { .. } => self.fill,
            AgentAction::Note { .. } => self.note,
            AgentAction::Scroll { .. } => self.scroll,
            AgentAction::Screenshot => self.screenshot,
            AgentAction::Material => self.material,
            AgentAction::Open { .. } => self.open,
            AgentAction::Pair { .. } => self.pair,
            AgentAction::Navigate { .. } => self.navigate,
            AgentAction::Download { .. } => self.download,
            AgentAction::Classify { .. } => self.classify,
            AgentAction::Organize { .. } => self.organize,
            AgentAction::Markdown { .. } => self.markdown,
            AgentAction::DownloadStatus => self.download,
            _ => !action.writes(),
        }
    }
}
struct Active {
    grant: Grant,
    end: Instant,
    buttons: BTreeMap<String, String>,
    fields: BTreeMap<String, String>,
    links: BTreeMap<String, String>,
    confirmed: bool,
    require_observation: bool,
    history: VecDeque<Audit>,
    policy: AgentPolicy,
}
impl Effect {
    fn label(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Blocked => "blocked",
            Self::Uncertain => "review",
        }
    }
}
impl Active {
    fn recent(&self) -> Vec<Value> {
        self.history
            .iter()
            .map(|a| {
                json!({
                    "request":a.request.to_string(), "action":a.label,
                    "time_ms":a.time_ms, "state":a.effect.label()
                })
            })
            .collect()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum AgentAction {
    Advance,
    Tabs,
    Tasks,
    Wait { milliseconds: u16 },
    Observe,
    Capture,
    Screenshot,
    Material,
    Open { link: String },
    Pair { link: String },
    Navigate { link: String },
    Download { link: String },
    Classify { folder: String },
    Organize { task: String },
    Markdown { body: String },
    DownloadStatus,
    Scroll { dx: i32, dy: i32 },
    Fill { element: String, text: String },
    Click { element: String },
    Note { body: String },
}

impl AgentAction {
    pub fn writes(&self) -> bool {
        !matches!(
            self,
            Self::Observe
                | Self::Capture
                | Self::Advance
                | Self::Tabs
                | Self::Tasks
                | Self::Wait { .. }
                | Self::Screenshot
                | Self::Material
        )
    }
    pub fn link(&self) -> Option<&str> {
        match self {
            Self::Open { link }
            | Self::Pair { link }
            | Self::Navigate { link }
            | Self::Download { link } => Some(link),
            _ => None,
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            Self::Advance => "继续下一份核准的只读文档",
            Self::Tabs => "列出获准页面",
            Self::Tasks => "查看本次授权的操作状态",
            Self::Wait { .. } => "有限等待并复核目标",
            Self::Observe => "查看可见内容与控件",
            Self::Capture => "提取可见正文和选段",
            Self::Screenshot => "请求主人审查过的截图",
            Self::Material => "请求主人挑选的一段资料",
            Self::Open { .. } => "另建同站后台标签",
            Self::Pair { .. } => "并排打开同站链接",
            Self::Navigate { .. } => "准备原页导航草稿",
            Self::Download { .. } => "准备下载草稿",
            Self::Classify { .. } => "建议为当前页的书签分类",
            Self::Markdown { .. } => "保存本机 Markdown",
            Self::DownloadStatus => "分享本次下载所处阶段",
            Self::Organize { task } => match task.as_str() {
                "first" => "把本页排到同组最前",
                "last" => "把本页排到同组最后",
                "workspace" => "在后台新建空白独立工作区",
                "bookmarked" => "查询此页是否已收藏",
                "close_review" => "打开本页关闭确认框",
                "selected_first" => "将勾选标签移到组首",
                "selected_last" => "将勾选标签移到组尾",
                _ => "无效的整理操作",
            },
            Self::Scroll { .. } => "滚动本页",
            Self::Fill { .. } => "填写普通文本框",
            Self::Click { .. } => "点击已观察的控件",
            Self::Note { .. } => "在此项目保存笔记",
        }
    }
    fn validate(&self) -> Result<(), String> {
        let element_ok = |e: &str| {
            !e.is_empty()
                && e.len() <= 128
                && e.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b))
        };
        let valid = match self {
            Self::Open { link }
            | Self::Pair { link }
            | Self::Navigate { link }
            | Self::Download { link } => {
                link.len() == 32 && link.bytes().all(|v| v.is_ascii_hexdigit())
            }
            Self::Wait { milliseconds } => (1..=10_000).contains(milliseconds),
            Self::Organize { task } => matches!(
                task.as_str(),
                "first"
                    | "last"
                    | "workspace"
                    | "bookmarked"
                    | "close_review"
                    | "selected_first"
                    | "selected_last"
            ),
            Self::Classify { folder } => {
                let word =
                    |c: char| c.is_ascii_alphanumeric() || ('\u{4e00}'..='\u{9fff}').contains(&c);
                folder == folder.trim()
                    && folder.chars().count() <= 24
                    && folder.chars().any(word)
                    && folder
                        .chars()
                        .all(|c| word(c) || matches!(c, ' ' | '-' | '_'))
            }
            Self::Scroll { dx, dy } => {
                (*dx != 0 || *dy != 0) && dx.unsigned_abs() <= 4096 && dy.unsigned_abs() <= 4096
            }
            Self::Fill { element, text } => {
                element_ok(element)
                    && text.len() <= 4096
                    && text.encode_utf16().count() <= 2048
                    && !text.contains(char::is_control)
                    && scrub::label(text.trim(), 4096) == text.trim()
                    && !text.to_ascii_uppercase().contains("PRIVATE KEY-----")
                    && !text.trim().is_empty()
            }
            Self::Click { element } => element_ok(element),
            Self::Note { body } | Self::Markdown { body } => {
                !body.trim().is_empty()
                    && body.len() <= 32 * 1024
                    && !body.chars().any(|c| {
                        (c.is_control() && !matches!(c, '\t' | '\n'))
                            || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                    })
            }
            _ => true,
        };
        valid
            .then_some(())
            .ok_or_else(|| "元素标识、文本或滚动范围不正确".into())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub id: u64,
    pub client: u64,
    pub lease: u64,
    pub target: Target,
    pub action: AgentAction,
    operation: Option<String>,
}

impl Request {
    /// Arbitrary buttons may submit data. A page cannot mark its own buttons
    /// as safe. These actions require a separate host UI decision per request.
    pub fn requires_confirmation(&self) -> bool {
        matches!(
            self.action,
            AgentAction::Click { .. }
                | AgentAction::Note { .. }
                | AgentAction::Screenshot
                | AgentAction::Material
                | AgentAction::Open { .. }
                | AgentAction::Pair { .. }
                | AgentAction::Navigate { .. }
                | AgentAction::Download { .. }
                | AgentAction::Classify { .. }
                | AgentAction::Organize { .. }
                | AgentAction::Markdown { .. }
                | AgentAction::DownloadStatus
        )
    }
    pub fn operation(&self) -> Option<&str> {
        self.operation.as_deref()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Blocked,
    Uncertain,
    Completed,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Audit {
    pub client: u64,
    pub request: u64,
    pub target: Target,
    pub label: &'static str,
    pub effect: Effect,
    pub time_ms: u64,
}
fn timestamp() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis().min(u64::MAX as u128) as u64)
}

struct Session {
    client: Client,
    identity: [u8; 32],
    pending: bool,
    active: Option<Active>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Queued,
    Examining,
    Sent,
}
struct Work {
    req: Request,
    rpc_id: String,
    phase: Phase,
    approved: bool,
    database: Database,
    tx: oneshot::Sender<Reply>,
    expires: Instant,
    ready: Instant,
    signature: Option<[u8; 32]>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Database {
    None,
    Reserved,
    Claimed,
}

/// Single-use credential for a local record posted to a separate SQLite thread.
/// Validate in the writer, after leaving the dispatch queue, immediately
/// before committing. Revoking a reserved operation is a known non-write.
/// After claim, a lost commit response is intentionally uncertain.
pub struct NotePermit {
    core: Shared,
    request: Request,
}
impl NotePermit {
    pub fn claim(self) -> Result<(), String> {
        let mut core = self.core.lock().map_err(|_| STALE)?;
        core.expire();
        let r = &self.request;
        if !core.valid(r, Some(r.target)) {
            return Err(STALE.into());
        }
        let work = core.work.get_mut(&r.id).ok_or(STALE)?;
        if work.req != *r
            || work.phase != Phase::Sent
            || !work.approved
            || work.database != Database::Reserved
        {
            return Err(STALE.into());
        }
        work.database = Database::Claimed;
        Ok(())
    }
}
#[derive(Clone, Copy)]
struct Receipt {
    signature: [u8; 32],
    effect: Effect,
}
/// Retained only for a dispatched write whose response was lost. Never
/// persist the note, input text, page contents, lease or database handle.
enum Completion {
    Note,
    Bookmark,
    Scroll,
    Element(String),
}
struct Outstanding {
    key: String,
    signature: [u8; 32],
    client: u64,
    target: Target,
    expected: Completion,
}

#[derive(Default)]
pub(crate) struct Core {
    sessions: BTreeMap<u64, Session>,
    work: BTreeMap<u64, Work>,
    revoked: VecDeque<Grant>,
    receipts: BTreeMap<String, Receipt>,
    outstanding: BTreeMap<u64, Outstanding>,
    audit: VecDeque<Audit>,
    next: u64,
}

impl Core {
    fn id(&mut self) -> Result<u64, String> {
        // Separate from UI command IDs, while exactly representable in JS.
        if self.next == 0 {
            self.next = (1 << 52) | (nonce()? as u64 & ((1 << 48) - 1));
        }
        self.next += 1;
        Ok(self.next)
    }
    pub(crate) fn connect(
        &mut self,
        pid: u32,
        process: String,
        identity: [u8; 32],
    ) -> Result<u64, String> {
        if self.sessions.len() >= 8 {
            return Err("连接数量达到上限".into());
        }
        let id = self.id()?;
        let client = Client {
            id,
            offer: 0,
            name: "待识别".into(),
            process,
            pid,
            goal: None,
        };
        self.sessions.insert(
            id,
            Session {
                client,
                identity,
                pending: false,
                active: None,
            },
        );
        Ok(id)
    }
    pub(crate) fn identify(&mut self, id: u64, label: &str) {
        if let Some(s) = self.sessions.get_mut(&id)
            && s.client.offer == 0
        {
            s.client.offer = id;
            s.client.name = scrub::label(label, 48);
            if s.client.name.is_empty() {
                s.client.name = "本机客户端".into();
            }
            s.pending = true;
        }
    }
    fn pending_client(&self, offer: u64) -> Option<u64> {
        self.sessions.values().find_map(|s| {
            (offer != 0 && s.pending && s.active.is_none() && s.client.offer == offer)
                .then_some(s.client.id)
        })
    }
    fn grant(
        &mut self,
        client: u64,
        target: Target,
        write: bool,
        seconds: u32,
    ) -> Result<Grant, String> {
        self.expire();
        if !(1..=3600).contains(&seconds)
            || target.tab == 0
            || target.document == 0
            || target.workspace == 0
            || target.environment == 0
        {
            return Err("请选择已加载的普通网页，授权时间最多 60 分钟".into());
        }
        if !self
            .sessions
            .get(&client)
            .is_some_and(|s| s.pending && s.active.is_none())
        {
            return Err("申请已关闭或已处理".into());
        }
        if self.sessions.values().any(|s| {
            s.active
                .as_ref()
                .is_some_and(|a| a.grant.target.tab == target.tab)
        }) {
            return Err("此页面已有协作者，请先取回控制".into());
        }
        let lease = (nonce()? as u64 & ((1 << 52) - 1)) | (1 << 52);
        let grant = Grant {
            client,
            target,
            lease,
            write,
            ttl_ms: seconds * 1000,
        };
        let s = self.sessions.get_mut(&client).unwrap();
        s.pending = false;
        s.active = Some(Active {
            grant,
            end: Instant::now() + Duration::from_secs(seconds.into()),
            buttons: BTreeMap::new(),
            fields: BTreeMap::new(),
            links: BTreeMap::new(),
            confirmed: true,
            require_observation: false,
            history: VecDeque::new(),
            policy: if write {
                AgentPolicy::interactive()
            } else {
                AgentPolicy::default()
            },
        });
        Ok(grant)
    }
    pub(crate) fn expire(&mut self) {
        let now = Instant::now();
        let expired = self
            .sessions
            .iter()
            .filter(|(_, s)| s.active.as_ref().is_some_and(|a| now >= a.end))
            .map(|(id, _)| *id)
            .collect::<Vec<_>>();
        for id in expired {
            self.release(id);
        }
        let timeout = self
            .work
            .iter()
            .filter(|(_, w)| now >= w.expires)
            .map(|(id, _)| *id)
            .collect::<Vec<_>>();
        for id in timeout {
            self.cancel(id, "操作已过期");
        }
    }
    pub(crate) fn disconnect(&mut self, client: u64) {
        self.release(client);
        self.sessions.remove(&client);
    }
    pub(crate) fn release(&mut self, client: u64) {
        if let Some(s) = self.sessions.get_mut(&client) {
            if let Some(active) = s.active.take() {
                self.revoked.push_back(active.grant);
            }
            s.pending = false;
            s.client.goal = None;
        }
        let ids = self
            .work
            .iter()
            .filter(|(_, w)| w.req.client == client)
            .map(|(id, _)| *id)
            .collect::<Vec<_>>();
        for id in ids {
            self.cancel(id, "已阻止，授权已撤销");
        }
    }
    fn shutdown(&mut self) {
        for id in self.sessions.keys().copied().collect::<Vec<_>>() {
            self.disconnect(id);
        }
    }
    pub(crate) fn request_access(&mut self, id: u64, goal: Option<&str>) -> Result<(), String> {
        self.expire();
        let s = self.sessions.get(&id).ok_or(STALE)?;
        if s.active.is_some() {
            // A receipt for the previous goal is never approval of a new
            // one, including while the engine acknowledgment is in flight.
            if s.client.goal.as_deref() != goal {
                return Err("此授权对应原任务，请先释放后提交新申请".into());
            }
        } else {
            if goal.is_some_and(|v| {
                v.trim().is_empty()
                    || v.chars().count() > 160
                    || v.contains(char::is_control)
                    || scrub::label(v, 160) != v
                    || v.contains("://")
            }) {
                return Err("请使用简短的任务说明，不含链接或敏感字段".into());
            }
            if s.pending && s.client.goal.is_some() && s.client.goal.as_deref() != goal {
                return Err("申请信息已锁定，请先释放原申请".into());
            }
            if s.pending && s.client.goal.as_deref() == goal {
                return Ok(());
            }
            let offer = self.id()?;
            let s = self.sessions.get_mut(&id).ok_or(STALE)?;
            s.client.offer = offer;
            s.pending = true;
            s.client.goal = goal.map(String::from);
        }
        Ok(())
    }
    pub(crate) fn status(&mut self, client: u64) -> Reply {
        self.expire();
        let session = self.sessions.get(&client).ok_or(STALE)?;
        if let Some(a) = &session.active {
            if !a.confirmed {
                return Ok(json!({"state":"confirming"}));
            }
            let t = a.grant.target;
            Ok(
                json!({"state":"authorized","lease":a.grant.lease.to_string(),"workspace":t.workspace.to_string(),"environment":t.environment.to_string(),"tab":t.tab.to_string(),"document":t.document.to_string(),"write":a.grant.write,"permissions":a.policy,"remaining_ms":a.end.saturating_duration_since(Instant::now()).as_millis()}),
            )
        } else {
            Ok(json!({"state":if session.pending{"pending"}else{"no_access"}}))
        }
    }
    pub(crate) fn can_reply(&mut self, client: u64, lease: &str) -> bool {
        self.expire();
        self.sessions
            .get(&client)
            .and_then(|s| s.active.as_ref())
            .is_some_and(|active| active.confirmed && active.grant.lease.to_string() == lease)
    }
    // Administrative calls cannot wait behind the work they are intended to
    // inspect or cancel. They run under the same lock as dispatch, never
    // access the page and never return submitted arguments or page content.
    pub(crate) fn progress(&mut self, client: u64, lease: &str, cancel: Option<u64>) -> Reply {
        self.expire();
        let active = self
            .sessions
            .get(&client)
            .and_then(|s| s.active.as_ref())
            .filter(|a| a.confirmed && a.grant.lease.to_string() == lease)
            .ok_or(STALE)?;
        let grant = active.grant;
        let owned = |w: &Work| {
            w.req.client == client && w.req.lease == grant.lease && w.req.target == grant.target
        };
        let mut cancelled = false;
        if let Some(id) = cancel {
            if self.work.get(&id).is_some_and(owned) {
                self.cancel(id, "客户端取消了本次请求");
                cancelled = true;
            } else if !active.history.iter().any(|a| a.request == id) {
                return Err("本次授权内未找到该操作".into());
            }
        }
        let active = self
            .sessions
            .get(&client)
            .and_then(|s| s.active.as_ref())
            .ok_or(STALE)?;
        if let Some(id) = cancel {
            let outcome = active.history.iter().find(|a| a.request == id);
            // The legacy tasks listing doesn't retain its own audit entry.
            let effect = outcome.map_or(Effect::Blocked, |row| row.effect);
            return Ok(json!({"request": id.to_string(), "cancelled":cancelled,
                "state":effect.label(), "repeat":false}));
        }
        let now = Instant::now();
        let pending = self.work.values().filter(|w| owned(w))
            .map(|w| json!({"request":w.req.id.to_string(), "action":w.req.action.label(),
                "remaining_ms":w.expires.min(active.end).saturating_duration_since(now).as_millis(),
                "state":match w.phase {
                    Phase::Queued => "queued",
                    Phase::Examining if w.req.requires_confirmation() && !w.approved => "awaiting_confirmation",
                    Phase::Examining => "checking",
                    Phase::Sent if w.database==Database::Reserved => "reserved",
                    Phase::Sent => "dispatched",
                }
            })).collect::<Vec<_>>();
        Ok(json!({"pending":pending,"recent":active.recent()}))
    }
    pub(crate) fn cancel_rpc(&mut self, client: u64, rid: &str) -> bool {
        let ids = self
            .work
            .iter()
            .filter(|(_, w)| w.req.client == client && w.rpc_id == rid)
            .map(|(id, _)| *id)
            .collect::<Vec<_>>();
        let found = !ids.is_empty();
        for id in ids {
            self.cancel(id, "已取消");
        }
        found
    }
    pub(crate) fn rpc_pending(&self, client: u64, rid: &str) -> bool {
        self.work
            .values()
            .any(|w| w.req.client == client && w.rpc_id == rid)
    }
    fn cancel(&mut self, id: u64, reason: &str) {
        if let Some(w) = self.work.remove(&id) {
            let attempted =
                w.phase == Phase::Sent && w.req.action.writes() && w.database != Database::Reserved;
            self.finish(
                w,
                Err(if attempted { REVIEW } else { reason }.into()),
                if attempted {
                    Effect::Uncertain
                } else {
                    Effect::Blocked
                },
            );
        }
    }
    fn finish(&mut self, w: Work, reply: Reply, effect: Effect) {
        if let (Some(key), Some(signature)) = (&w.req.operation, w.signature) {
            self.receipts
                .insert(key.clone(), Receipt { signature, effect });
            if effect == Effect::Uncertain && w.phase == Phase::Sent {
                let expected = match &w.req.action {
                    AgentAction::Scroll { .. } => Some(Completion::Scroll),
                    AgentAction::Fill { element, .. } | AgentAction::Click { element } => {
                        Some(Completion::Element(element.clone()))
                    }
                    AgentAction::Note { .. } if w.database == Database::Claimed => {
                        Some(Completion::Note)
                    }
                    AgentAction::Classify { .. } if w.database == Database::Claimed => {
                        Some(Completion::Bookmark)
                    }
                    _ => None,
                };
                if let Some(expected) = expected {
                    self.outstanding.insert(
                        w.req.id,
                        Outstanding {
                            key: key.clone(),
                            signature,
                            client: w.req.client,
                            target: w.req.target,
                            expected,
                        },
                    );
                }
            }
        }
        if self.audit.len() >= 256 {
            self.audit.pop_front();
        }
        let audit = Audit {
            request: w.req.id,
            client: w.req.client,
            target: w.req.target,
            label: w.req.action.label(),
            effect,
            time_ms: timestamp(),
        };
        if let Some(active) = self
            .sessions
            .get_mut(&w.req.client)
            .and_then(|s| s.active.as_mut())
            && active.grant.lease == w.req.lease
            && active.grant.target == w.req.target
            && !matches!(w.req.action, AgentAction::Tasks)
        {
            if active.history.len() >= 20 {
                active.history.pop_front();
            }
            active.history.push_back(audit.clone());
        }
        self.audit.push_back(audit);
        let _ = w.tx.send(reply);
    }
    fn reconcile(&mut self, id: u64, target: Target, page: Option<&Value>, bookmark: bool) -> bool {
        let Some(item) = self.outstanding.get(&id) else {
            return false;
        };
        if item.target != target {
            return false;
        }
        let exact = match (&item.expected, page) {
            (Completion::Note, None) => !bookmark,
            (Completion::Bookmark, None) => bookmark,
            (Completion::Element(element), Some(v)) => {
                v["ok"] == true && v["element"].as_str() == Some(element.as_str())
            }
            (Completion::Scroll, Some(v)) => {
                v["ok"] == true && v["scroll"].is_number() && v.get("element").is_none()
            }
            _ => false,
        };
        if !exact {
            return false;
        }
        let Some(receipt) = self.receipts.get_mut(&item.key) else {
            return false;
        };
        if receipt.signature != item.signature || receipt.effect != Effect::Uncertain {
            return false;
        }
        receipt.effect = Effect::Completed;
        let update = |row: &mut Audit| {
            if row.request == id
                && row.target == target
                && row.client == item.client
                && row.effect == Effect::Uncertain
            {
                row.effect = Effect::Completed;
                row.time_ms = timestamp();
            }
        };
        self.audit.iter_mut().for_each(&update);
        if let Some(active) = self
            .sessions
            .get_mut(&item.client)
            .and_then(|s| s.active.as_mut())
        {
            active.history.iter_mut().for_each(update);
        }
        self.outstanding.remove(&id);
        true
    }

    pub(crate) fn queue(
        &mut self,
        client: u64,
        rpc_id: String,
        grant: &str,
        operation: Option<String>,
        action: AgentAction,
    ) -> Result<Pending, String> {
        self.expire();
        action.validate()?;
        let session = self.sessions.get(&client).ok_or(STALE)?;
        let active = session.active.as_ref().ok_or("请在浏览器内授权指定页面")?;
        let g = active.grant;
        if !active.confirmed || g.lease.to_string() != grant {
            return Err(STALE.into());
        }
        if action.writes() && !g.write {
            return Err("本次仅授权读取".into());
        }
        if !active.policy.permits(&action) {
            return Err("此动作不在当前页面授权范围内".into());
        }
        if self.work.len() >= QUEUE
            || self
                .work
                .values()
                .filter(|w| w.req.client == client)
                .count()
                >= 12
        {
            return Err("本机队列已满".into());
        }
        if self
            .work
            .values()
            .any(|w| w.req.client == client && w.rpc_id == rpc_id)
        {
            return Err("请求编号重复".into());
        }
        let (tx, rx) = oneshot::channel();
        let signature = if action.writes() {
            let op = operation.as_deref().ok_or("写入需要唯一操作编号")?;
            if !(8..=96).contains(&op.len())
                || !op
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            {
                return Err("需要有效的操作编号".into());
            }
            let mut digest = Sha256::new();
            digest.update(session.identity);
            digest.update(serde_json::to_vec(&(g.target, &action)).map_err(|_| "动作格式有误")?);
            let signature: [u8; 32] = digest.finalize().into();
            if let Some(record) = self.receipts.get(op) {
                if signature != record.signature {
                    return Err("此操作编号已用于其他内容、目标或客户端".into());
                }
                let reply = match record.effect {
                    Effect::Completed => Ok(json!({"ok":true,"already_completed":true})),
                    Effect::Blocked => Err("旧操作已阻止，需重新观察后用新编号提出".into()),
                    Effect::Uncertain => Err(REVIEW.into()),
                };
                let _ = tx.send(reply);
                return Ok(rx);
            }
            if self.receipts.len() + self.work.len() >= LIMIT {
                return Err("本次协作已达到写入限制，请停止并核对结果".into());
            }
            if self
                .work
                .values()
                .any(|w| w.req.operation.as_deref() == Some(op))
            {
                return Err("此操作正在处理，未重复执行".into());
            }
            Some(signature)
        } else {
            if operation.is_some() {
                return Err("读取不需要写入编号".into());
            }
            None
        };
        let id = self.id()?;
        let ready = Instant::now()
            + match &action {
                AgentAction::Wait { milliseconds } => Duration::from_millis((*milliseconds).into()),
                _ => Duration::ZERO,
            };
        let req = Request {
            id,
            client,
            lease: g.lease,
            target: g.target,
            action,
            operation,
        };
        self.work.insert(
            id,
            Work {
                req,
                rpc_id,
                phase: Phase::Queued,
                approved: false,
                database: Database::None,
                tx,
                expires: Instant::now() + CALL_TIME,
                ready,
                signature,
            },
        );
        Ok(rx)
    }

    fn poll(&mut self) -> Option<Request> {
        self.expire();
        let id = self
            .work
            .iter()
            .find(|(_, w)| {
                w.phase == Phase::Queued
                    && Instant::now() >= w.ready
                    && !self.work.values().any(|other| {
                        other.req.target.tab == w.req.target.tab
                            && (other.phase != Phase::Queued || other.req.id < w.req.id)
                    })
            })
            .map(|(id, _)| *id)?;
        let w = self.work.get_mut(&id)?;
        w.phase = Phase::Examining;
        Some(w.req.clone())
    }
    fn valid(&self, r: &Request, current: Option<Target>) -> bool {
        current == Some(r.target)
            && self
                .sessions
                .get(&r.client)
                .and_then(|s| s.active.as_ref())
                .is_some_and(|a| {
                    a.confirmed
                        && a.grant.target == r.target
                        && a.grant.lease == r.lease
                        && (a.grant.write || !r.action.writes())
                        && a.policy.permits(&r.action)
                        && a.end > Instant::now()
                })
    }
    fn dispatch(
        &mut self,
        r: Request,
        current: Option<Target>,
        invoke: impl FnOnce(&AgentAction) -> Result<Option<Value>, String>,
    ) -> Result<(), String> {
        self.expire();
        if !self.valid(&r, current) {
            if self.work.get(&r.id).is_some_and(|w| w.req == r) {
                self.cancel(r.id, STALE);
            }
            return Err(STALE.into());
        }
        let w = self.work.get_mut(&r.id).ok_or(STALE)?;
        if w.req != r || w.phase != Phase::Examining {
            return Err(STALE.into());
        }
        if w.req.requires_confirmation() && !w.approved {
            self.cancel(r.id, "该动作需要单独确认");
            return Err("该动作需要单独确认".into());
        }
        if matches!(
            r.action,
            AgentAction::Note { .. } | AgentAction::Classify { .. } | AgentAction::Markdown { .. }
        ) && w.database != Database::Reserved
        {
            self.cancel(r.id, "未保留单次写入许可");
            return Err(STALE.into());
        }
        let mut local = None;
        let mut rejected = false;
        if let Some(active) = self
            .sessions
            .get_mut(&r.client)
            .and_then(|s| s.active.as_mut())
        {
            match &r.action {
                AgentAction::Tabs => {
                    let t = active.grant.target;
                    local = Some(json!({"tabs":[{"workspace":t.workspace.to_string(),
                        "environment":t.environment.to_string(),"tab":t.tab.to_string(),
                        "document":t.document.to_string(),"write":active.grant.write}]}));
                }
                AgentAction::Tasks => {
                    local = Some(json!({"recent":active.recent()}));
                }
                AgentAction::Wait { milliseconds } => {
                    local = Some(
                        json!({"waited_ms":milliseconds,"document":r.target.document.to_string()}),
                    );
                }
                AgentAction::Click { element } => {
                    rejected = active.buttons.remove(element).is_none();
                }
                AgentAction::Fill { element, .. } => {
                    rejected =
                        active.require_observation && active.fields.remove(element).is_none();
                }
                AgentAction::Open { link }
                | AgentAction::Pair { link }
                | AgentAction::Navigate { link }
                | AgentAction::Download { link } => {
                    rejected = active.links.remove(link).is_none();
                }
                AgentAction::Observe => {
                    active.buttons.clear();
                    active.fields.clear();
                    active.links.clear();
                }
                _ => {}
            }
        }
        if rejected {
            self.cancel(r.id, "未识别或已使用的控件，请重新观察页面");
            return Err(STALE.into());
        }
        if let Some(value) = local {
            let work = self.work.remove(&r.id).ok_or(STALE)?;
            self.finish(work, Ok(value), Effect::Completed);
            return Ok(());
        }
        // Keep the dispatch and final lease check serialized with explicit
        // cancellation. The closure may only enqueue; never wait for a page.
        match invoke(&r.action) {
            Ok(Some(v)) => {
                w.phase = Phase::Sent;
                self.complete(r.id, current, Ok(v));
                Ok(())
            }
            Ok(None) => {
                w.phase = Phase::Sent;
                Ok(())
            }
            Err(e) => {
                self.cancel(r.id, "浏览器拒绝了此动作");
                Err(e)
            }
        }
    }
    fn complete(&mut self, id: u64, current: Option<Target>, result: Reply) -> bool {
        self.expire();
        let Some(w) = self.work.get(&id) else {
            return false;
        };
        if w.phase != Phase::Sent {
            return false;
        }
        if w.database == Database::Reserved {
            self.cancel(id, "未获得本地资料提交许可");
            return false;
        }
        if !self.valid(&w.req, current) {
            self.cancel(id, STALE);
            return false;
        }
        let w = self.work.remove(&id).unwrap();
        // Never forward unfiltered CEF events or arbitrary strings from errors.
        let mut filtered = result.and_then(|v| sanitize(&w.req.action, v));
        if matches!(w.req.action, AgentAction::Observe)
            && let Ok(v) = &mut filtered
            && let Some(active) = self
                .sessions
                .get_mut(&w.req.client)
                .and_then(|s| s.active.as_mut())
        {
            for link in v["links"].as_array_mut().into_iter().flatten() {
                if let Some(url) = link["url"].as_str() {
                    let mut h = Sha256::new();
                    h.update(w.req.lease.to_be_bytes());
                    h.update(w.req.id.to_be_bytes());
                    h.update(url.as_bytes());
                    let token = format!("{:x}", h.finalize())[..32].to_owned();
                    active.links.insert(token.clone(), url.into());
                    link["link"] = Value::String(token);
                }
            }
            for e in v["elements"].as_array().into_iter().flatten() {
                if e["tag"] == "button"
                    && e["type"] == "button"
                    && let (Some(id), Some(label)) = (e["element"].as_str(), e["label"].as_str())
                    && !label.is_empty()
                    && !id.is_empty()
                {
                    active.buttons.insert(id.into(), label.into());
                } else if ((e["tag"] == "input"
                    && matches!(e["type"].as_str(), Some("text" | "search")))
                    || (e["tag"] == "textarea" && e["type"] == "textarea"))
                    && let (Some(id), Some(label)) = (e["element"].as_str(), e["label"].as_str())
                    && !id.is_empty()
                    && !label.is_empty()
                {
                    active.fields.insert(id.into(), label.into());
                }
            }
        }
        let effect = if filtered.is_ok() {
            Effect::Completed
        } else if w.req.action.writes() {
            Effect::Uncertain
        } else {
            Effect::Blocked
        };
        let reply = filtered.map_err(|_| {
            if effect == Effect::Uncertain {
                REVIEW.to_owned()
            } else {
                "页面读取失败，未返回资料".into()
            }
        });
        self.finish(w, reply, effect);
        true
    }
}

/// Only ordinary, fully visible same-origin HTTPS links from the renderer
/// are eligible. The client supplies a one-use reference, never an address.
pub fn agent_link(page: &str, raw: &str) -> Option<String> {
    let base = url::Url::parse(page).ok()?;
    let link = url::Url::parse(raw).ok()?;
    if raw.len() > 512
        || raw.contains(['%', '\\', '@', '?', '#'])
        || raw.contains(char::is_whitespace)
        || base.scheme() != "https"
        || link.scheme() != "https"
        || link.origin() != base.origin()
        || !base.username().is_empty()
        || base.password().is_some()
        || scrub::source_url(raw).as_deref() != Some(raw)
        || link.path_segments()?.any(|s| {
            s.len() > 64 || {
                let p = s.to_ascii_lowercase();
                [
                    "auth",
                    "session",
                    "token",
                    "apikey",
                    "password",
                    "logout",
                    "log-out",
                    "signout",
                    "sign-out",
                    "login",
                    "signin",
                    "verify",
                    "delete",
                    "revoke",
                    "remove",
                    "checkout",
                    "payment",
                    "confirm",
                    "unsubscribe",
                    "transfer",
                    "reset",
                    "secret",
                    "credential",
                    "billing",
                    "purchase",
                ]
                .iter()
                .any(|word| p.contains(*word))
            }
        })
    {
        return None;
    }
    Some(raw.to_owned())
}
pub fn agent_excerpt(text: &str) -> Result<String, String> {
    if text.trim().is_empty()
        || text.len() > 16 * 1024
        || text.chars().count() > 4096
        || text.lines().count() > 128
        || text.lines().any(|l| l.chars().count() > 512)
        || text.to_ascii_uppercase().contains("PRIVATE KEY-----")
    {
        return Err("请选择不含凭据的短摘录，最多 4096 字、128 行，每行最多 512 字".into());
    }
    let clean = text
        .lines()
        .map(scrub::handoff)
        .collect::<Vec<_>>()
        .join("\n");
    if clean.trim().is_empty() || clean.len() > 16 * 1024 || clean.chars().count() > 4096 {
        return Err("请缩短摘录后重新核对".into());
    }
    Ok(clean)
}
fn sanitize(action: &AgentAction, v: Value) -> Reply {
    if matches!(action, AgentAction::Advance) {
        if v["accepted"] != true {
            return Err(STALE.into());
        }
        return Ok(json!({"accepted":true,"next":"zhi_status"}));
    }
    if matches!(action, AgentAction::Screenshot) {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let b64 = v["png"]
            .as_str()
            .filter(|p| p.len() <= 614_400)
            .ok_or(STALE)?;
        let png = STANDARD.decode(b64).map_err(|_| STALE)?;
        if png.len() < 45
            || png.len() > 448 * 1024
            || !png.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
        {
            return Err(STALE.into());
        }
        let width = u32::from_be_bytes(png[16..20].try_into().map_err(|_| STALE)?);
        let height = u32::from_be_bytes(png[20..24].try_into().map_err(|_| STALE)?);
        if !(1..=1280).contains(&width) || !(1..=1280).contains(&height) {
            return Err(STALE.into());
        }
        return Ok(json!({"mimeType":"image/png","data":b64,"width":width,"height":height}));
    }
    if matches!(action, AgentAction::Material) {
        let text = v["text"].as_str().ok_or(STALE)?;
        if agent_excerpt(text)? != text {
            return Err(STALE.into());
        }
        return Ok(json!({"text":text}));
    }
    if action.writes() {
        if v["ok"] != true {
            return Err("没有确认写入结果".into());
        }
        if matches!(action, AgentAction::DownloadStatus) {
            let phase = v["phase"].as_str().ok_or(STALE)?;
            if !matches!(
                phase,
                "unconfirmed"
                    | "queued"
                    | "running"
                    | "paused"
                    | "verifying"
                    | "completed"
                    | "failed"
                    | "changed"
                    | "cancelled"
                    | "unknown"
            ) {
                return Err(STALE.into());
            }
            return Ok(json!({"ok":true,"phase":phase}));
        }
        if matches!(action, AgentAction::Markdown { .. }) {
            return Ok(json!({"ok":true,"state":"saved_markdown"}));
        }
        if let AgentAction::Organize { task } = action {
            if task == "bookmarked" {
                let saved = v["saved"].as_bool().ok_or(STALE)?;
                return Ok(json!({"ok":true,"saved":saved}));
            }
            return Ok(json!({"ok":true,"task":task,"new_page_authorized":false}));
        }
        if let Some(state) = match action {
            AgentAction::Open { .. } => Some("created_background_tab"),
            AgentAction::Pair { .. } => Some("created_pair"),
            AgentAction::Navigate { .. } => Some("navigation_draft_only"),
            AgentAction::Download { .. } if v["state"] == "queued" => Some("queued"),
            AgentAction::Download { .. } => Some("download_draft_only"),
            _ => None,
        } {
            if v["state"] != state {
                return Err(STALE.into());
            }
            return Ok(json!({"ok":true,"state":state,"new_page_authorized":false}));
        }
        return Ok(json!({"ok":true}));
    }
    if !v.is_object() {
        return Err("未收到页面内容".into());
    }
    let field = |v: &Value, limit| scrub::label(v.as_str().unwrap_or(""), limit);
    let url = |v: &Value| v.as_str().and_then(scrub::source_url).unwrap_or_default();
    let text = |v: &Value, limit: usize| {
        v.as_str()
            .unwrap_or("")
            .split('\n')
            .take(2000)
            .map(|l| scrub::label(l, 4096))
            .collect::<Vec<_>>()
            .join("\n")
            .chars()
            .take(limit)
            .collect::<String>()
    };
    let mut cleaned = json!({"title":field(&v["title"],180),"url":url(&v["url"]),"text":text(&v["text"],80_000),"selection":text(&v["selection"],8_000)});
    if matches!(action, AgentAction::Observe) {
        let elements=v["elements"].as_array().into_iter().flatten().take(256).filter(|e|!matches!(e["type"].as_str(),Some("password"|"file"|"hidden"))).map(|e|json!({
            "element":field(&e["element"],128),"tag":field(&e["tag"],32),"label":field(&e["label"],200),"type":field(&e["type"],32)
        })).collect::<Vec<_>>();
        cleaned["elements"] = Value::Array(elements);
        let page = cleaned["url"].as_str().unwrap_or("");
        let links = v["links"]
            .as_array()
            .into_iter()
            .flatten()
            .take(24)
            .filter_map(|row| {
                let url = agent_link(page, row["url"].as_str()?)?;
                let title = field(&row["title"], 120);
                (!title.is_empty()).then(|| json!({"title":title,"url":url}))
            })
            .collect();
        cleaned["links"] = Value::Array(links);
        let mut remaining = 3000;
        let mut tables = vec![];
        for table in v["tables"].as_array().into_iter().flatten().take(4) {
            let mut rows = vec![];
            for row in table.as_array().into_iter().flatten().take(12) {
                let mut cells = vec![];
                for cell in row.as_array().into_iter().flatten().take(8) {
                    if remaining == 0 {
                        break;
                    }
                    let text = field(cell, remaining.min(120));
                    remaining -= text.chars().count();
                    cells.push(Value::String(text));
                }
                if !cells.is_empty() {
                    rows.push(Value::Array(cells));
                }
            }
            if !rows.is_empty() {
                tables.push(Value::Array(rows));
            }
        }
        cleaned["tables"] = Value::Array(tables);
    } else {
        // Capture is an explicitly restricted CEF command. A full user
        // research capture might contain signed links, forms or tables.
        cleaned["links"] = json!([]);
        cleaned["tables"] = json!([]);
    }
    if cleaned.to_string().len() > 800 * 1024 {
        return Err("所选内容过长".into());
    }
    Ok(cleaned)
}

/// Owned by the interactive host. Creating a hub opens no socket or pipe.
#[derive(Default)]
pub struct AgentHub {
    core: Shared,
    #[cfg(windows)]
    listener: Option<crate::pipe::Listener>,
}
impl AgentHub {
    pub fn start(&mut self) -> Result<String, String> {
        let bridge = std::env::current_exe()
            .map_err(|_| "无法定位本机客户端")?
            .with_file_name("zhi-bridge.exe");
        self.start_with_bridge(&bridge)
    }
    pub fn start_with_bridge(&mut self, path: &Path) -> Result<String, String> {
        #[cfg(windows)]
        {
            if let Some(server) = &self.listener {
                if server.running() {
                    return Ok(server.instance.clone());
                }
                self.stop();
            }
            let server = crate::pipe::Listener::start(self.core.clone(), path)?;
            let id = server.instance.clone();
            self.listener = Some(server);
            Ok(id)
        }
        #[cfg(not(windows))]
        {
            let _ = path;
            Err("此版本仅支持 Windows 本机协作".into())
        }
    }
    pub fn instance(&self) -> Option<&str> {
        #[cfg(windows)]
        {
            self.listener
                .as_ref()
                .filter(|l| l.running())
                .map(|l| l.instance.as_str())
        }
        #[cfg(not(windows))]
        {
            None
        }
    }
    fn core(&self) -> std::sync::MutexGuard<'_, Core> {
        self.core.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn pending(&self) -> Vec<Client> {
        self.core()
            .sessions
            .values()
            .filter(|s| s.pending)
            .map(|s| s.client.clone())
            .collect()
    }
    pub fn client(&self, id: u64) -> Option<Client> {
        self.core().sessions.get(&id).map(|s| s.client.clone())
    }
    pub fn is_pending(&self, offer: u64) -> bool {
        self.core().pending_client(offer).is_some()
    }
    pub fn grant(
        &mut self,
        offer: u64,
        target: Target,
        write: bool,
        seconds: u32,
    ) -> Result<Grant, String> {
        let mut core = self.core();
        let id = core.pending_client(offer).ok_or(STALE)?;
        core.grant(id, target, write, seconds)
    }
    /// Browser grants remain unusable until the renderer acknowledges the
    /// exact document and lease. Match the specific visible application while
    /// holding the same lock as the grant. Synthetic hosts can use grant directly.
    pub fn prepare_grant(
        &mut self,
        offer: u64,
        target: Target,
        policy: AgentPolicy,
        seconds: u32,
    ) -> Result<Grant, String> {
        let mut core = self.core();
        let id = core.pending_client(offer).ok_or(STALE)?;
        let grant = core.grant(id, target, policy.writes(), seconds)?;
        let active = core
            .sessions
            .get_mut(&id)
            .and_then(|s| s.active.as_mut())
            .ok_or(STALE)?;
        active.confirmed = false;
        active.require_observation = true;
        active.policy = policy;
        Ok(grant)
    }
    pub fn policy(&self, grant: Grant) -> Option<AgentPolicy> {
        let core = self.core();
        let current = core.sessions.get(&grant.client)?.active.as_ref()?;
        (current.confirmed
            && current.grant.lease == grant.lease
            && current.grant.target == grant.target)
            .then_some(current.policy)
    }
    pub fn confirm_grant(&mut self, grant: Grant) -> Result<(), String> {
        let mut core = self.core();
        core.expire();
        let active = core
            .sessions
            .get_mut(&grant.client)
            .and_then(|s| s.active.as_mut())
            .ok_or(STALE)?;
        if active.grant != grant || active.confirmed {
            return Err(STALE.into());
        }
        active.confirmed = true;
        Ok(())
    }
    /// Used only by the native sheet to retire cancelled decisions.
    pub fn waiting_decision(&self, request: &Request) -> bool {
        let core = self.core();
        core.valid(request, Some(request.target))
            && core
                .work
                .get(&request.id)
                .is_some_and(|w| w.req == *request && w.phase == Phase::Examining && !w.approved)
    }
    pub fn grants(&self) -> Vec<Grant> {
        let mut core = self.core();
        core.expire();
        core.sessions
            .values()
            .filter_map(|s| {
                s.active.as_ref().filter(|a| a.confirmed).map(|a| Grant {
                    ttl_ms: a.end.saturating_duration_since(Instant::now()).as_millis() as u32,
                    ..a.grant
                })
            })
            .collect()
    }
    /// User-selected transfer. Invalidate all older requests under the same
    /// lock before creating a fresh offer. Renderer/site checks still follow.
    pub fn transfer_offer(
        &mut self,
        client: u64,
        lease: u64,
        from: Target,
        to: Target,
    ) -> Result<u64, String> {
        let mut core = self.core();
        core.expire();
        let s = core.sessions.get(&client).ok_or(STALE)?;
        if from.workspace != to.workspace
            || from.environment != to.environment
            || from.tab == to.tab
            || !s
                .active
                .as_ref()
                .is_some_and(|a| a.confirmed && a.grant.lease == lease && a.grant.target == from)
            || core.work.values().any(|w| w.req.client == client)
        {
            return Err("原授权已变化或仍有任务，请完成后重试".into());
        }
        let goal = s.client.goal.clone();
        core.release(client);
        core.request_access(client, goal.as_deref())?;
        Ok(core.sessions.get(&client).ok_or(STALE)?.client.offer)
    }
    pub fn reject(&mut self, offer: u64) {
        let mut core = self.core();
        if let Some(id) = core.pending_client(offer) {
            core.release(id);
        }
    }
    pub fn revoke(&mut self, tab: u64) {
        let mut core = self.core();
        let users = core
            .sessions
            .values()
            .filter(|s| s.active.as_ref().is_some_and(|a| a.grant.target.tab == tab))
            .map(|s| s.client.id)
            .collect::<Vec<_>>();
        for client in users {
            core.release(client);
        }
    }
    pub fn take_revoked(&mut self) -> Option<Grant> {
        let mut core = self.core();
        core.expire();
        core.revoked.pop_front()
    }
    pub fn poll(&mut self) -> Option<Request> {
        self.core().poll()
    }
    /// Only names observed in the last successful observation of this lease.
    pub fn button_label(&self, r: &Request) -> Option<String> {
        let AgentAction::Click { element } = &r.action else {
            return None;
        };
        let core = self.core();
        if !core.valid(r, Some(r.target))
            || core
                .work
                .get(&r.id)
                .is_none_or(|w| w.req != *r || w.phase != Phase::Examining)
        {
            return None;
        }
        core.sessions
            .get(&r.client)?
            .active
            .as_ref()?
            .buttons
            .get(element)
            .cloned()
    }
    pub fn link_destination(&self, r: &Request) -> Option<String> {
        let token = r.action.link()?;
        let core = self.core();
        if !core.valid(r, Some(r.target))
            || core
                .work
                .get(&r.id)
                .is_none_or(|w| w.req != *r || w.phase != Phase::Examining)
        {
            return None;
        }
        core.sessions
            .get(&r.client)?
            .active
            .as_ref()?
            .links
            .get(token)
            .cloned()
    }
    pub fn note_permit(&self, request: &Request) -> Result<NotePermit, String> {
        if !matches!(request.action, AgentAction::Note { .. }) {
            return Err(STALE.into());
        }
        self.record_permit(request)
    }
    pub fn markdown_permit(&self, request: &Request) -> Result<NotePermit, String> {
        if !matches!(request.action, AgentAction::Markdown { .. }) {
            return Err(STALE.into());
        }
        self.record_permit(request)
    }
    pub fn download_permit(&self, request: &Request) -> Result<NotePermit, String> {
        if !matches!(request.action, AgentAction::Download { .. }) {
            return Err(STALE.into());
        }
        self.record_permit(request)
    }
    pub fn bookmark_permit(&self, request: &Request) -> Result<NotePermit, String> {
        if !matches!(request.action, AgentAction::Classify { .. }) {
            return Err(STALE.into());
        }
        self.record_permit(request)
    }
    fn record_permit(&self, request: &Request) -> Result<NotePermit, String> {
        let mut core = self.core();
        core.expire();
        if !core.valid(request, Some(request.target)) {
            return Err(STALE.into());
        }
        let w = core.work.get_mut(&request.id).ok_or(STALE)?;
        if w.req != *request
            || w.phase != Phase::Examining
            || !w.approved
            || w.database != Database::None
        {
            return Err(STALE.into());
        }
        w.database = Database::Reserved;
        Ok(NotePermit {
            core: self.core.clone(),
            request: request.clone(),
        })
    }
    pub fn approve(&mut self, request: &Request) -> Result<(), String> {
        if request.action.link().is_some() && self.link_destination(request).is_none() {
            self.deny(request.clone());
            return Err("所选链接已失效，请重新观察网页".into());
        }
        if matches!(request.action, AgentAction::Click { .. })
            && self.button_label(request).is_none()
        {
            self.deny(request.clone());
            return Err("无法核对按钮，请重新观察原网页".into());
        }
        let mut core = self.core();
        core.expire();
        let w = core.work.get_mut(&request.id).ok_or(STALE)?;
        if w.req != *request || w.phase != Phase::Examining || w.approved {
            return Err(STALE.into());
        }
        w.approved = true;
        Ok(())
    }
    pub fn deny(&mut self, request: Request) {
        let mut core = self.core();
        if core.work.get(&request.id).is_some_and(|w| w.req == request) {
            core.cancel(request.id, "主人已拒绝");
        }
    }
    /// The closure is called exactly once on success. Return Ok(None) after
    /// enqueueing an asynchronous action and call complete on its final event.
    /// Do not re-enter this hub or wait for I/O from inside the closure.
    pub fn dispatch(
        &mut self,
        r: Request,
        current: Option<Target>,
        invoke: impl FnOnce(&AgentAction) -> Result<Option<Value>, String>,
    ) -> Result<(), String> {
        self.core().dispatch(r, current, invoke)
    }
    pub fn complete(&mut self, id: u64, current: Option<Target>, result: Reply) -> bool {
        self.core().complete(id, current, result)
    }
    /// A terminal page event has to match the expected CEF operation.
    /// In particular, an unrestricted capture is never an observe reply.
    pub fn complete_page(
        &mut self,
        id: u64,
        current: Option<Target>,
        kind: &str,
        result: Reply,
    ) -> bool {
        let mut core = self.core();
        let Some(work) = core.work.get(&id) else {
            return false;
        };
        let expected = match &work.req.action {
            AgentAction::Capture => "capture",
            AgentAction::Observe => "observe",
            AgentAction::Click { .. } | AgentAction::Fill { .. } | AgentAction::Scroll { .. } => {
                "result"
            }
            _ => return false,
        };
        let checked = result.and_then(|v| {
            if kind != expected || v["ok"] != true {
                return Err(STALE.into());
            }
            if let AgentAction::Click { element } | AgentAction::Fill { element, .. } =
                &work.req.action
                && v["element"].as_str() != Some(element.as_str())
            {
                return Err(STALE.into());
            }
            if matches!(work.req.action, AgentAction::Scroll { .. })
                && (!v["scroll"].is_number() || v.get("element").is_some())
            {
                return Err(STALE.into());
            }
            Ok(v)
        });
        core.complete(id, current, checked)
    }
    /// Host-only reconciliation after cancellation. No client is contacted
    /// and no command is replayed. The host checks the original ticket,
    /// document, tab and environment before calling this method.
    pub fn reconcile_page(&mut self, id: u64, target: Target, kind: &str, value: &Value) -> bool {
        kind == "result" && self.core().reconcile(id, target, Some(value), false)
    }
    /// Requires a committed note verified against the queued ticket, target
    /// and digest by the host. There is no corresponding RPC or MCP method.
    pub fn reconcile_note(&mut self, id: u64, target: Target) -> bool {
        self.core().reconcile(id, target, None, false)
    }
    /// Host must check the bookmark id, scope, prior version and exact folder.
    pub fn reconcile_bookmark(&mut self, id: u64, target: Target) -> bool {
        self.core().reconcile(id, target, None, true)
    }
    pub fn audit(&self) -> Vec<Audit> {
        self.core().audit.iter().cloned().collect()
    }
    pub fn audit_count(&self) -> usize {
        self.core().audit.len()
    }
    pub fn in_progress(&self, g: Grant) -> usize {
        let core = self.core();
        if core
            .sessions
            .get(&g.client)
            .and_then(|s| s.active.as_ref())
            .is_none_or(|a| {
                !a.confirmed
                    || a.end <= Instant::now()
                    || a.grant.lease != g.lease
                    || a.grant.target != g.target
            })
        {
            return 0;
        }
        core.work
            .values()
            .filter(|work| {
                work.req.client == g.client
                    && work.req.lease == g.lease
                    && work.req.target == g.target
            })
            .count()
    }
    pub fn stop(&mut self) {
        self.core().shutdown();
        #[cfg(windows)]
        if let Some(listener) = self.listener.take() {
            listener.close();
        }
        self.core().shutdown();
    }
}
impl Drop for AgentHub {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod approval_tests {
    use super::*;
    const TARGET: Target = Target {
        workspace: 1,
        environment: 2,
        tab: 3,
        document: 4,
    };
    fn session() -> (AgentHub, Grant) {
        let mut hub = AgentHub::default();
        let id = hub
            .core()
            .connect(781, "synthetic".into(), [7; 32])
            .unwrap();
        hub.core().identify(id, "synthetic");
        let grant = hub.grant(id, TARGET, true, 90).unwrap();
        (hub, grant)
    }
    fn reserve(hub: &mut AgentHub, g: Grant) -> (Pending, NotePermit, u64) {
        let reply = hub
            .core()
            .queue(
                g.client,
                "write".into(),
                &g.lease.to_string(),
                Some("save-test-1".into()),
                AgentAction::Note {
                    body: "已核对本页".into(),
                },
            )
            .unwrap();
        let req = hub.poll().unwrap();
        assert!(hub.note_permit(&req).is_err());
        hub.approve(&req).unwrap();
        let token = hub.note_permit(&req).unwrap();
        assert!(hub.note_permit(&req).is_err());
        let id = req.id;
        hub.dispatch(req, Some(TARGET), |_| Ok(None)).unwrap();
        (reply, token, id)
    }
    #[test]
    fn progress_preserves_uncertain_write_and_confirms_late_receipt() {
        for claimed in [false, true] {
            let (mut hub, g) = session();
            let (mut reply, permit, id) = reserve(&mut hub, g);
            let lease = g.lease.to_string();
            let mut permit = Some(permit);
            if claimed {
                permit.take().unwrap().claim().unwrap();
            }
            let before = hub.core().progress(g.client, &lease, None).unwrap();
            assert_eq!(before["pending"][0]["request"], id.to_string());
            assert_eq!(
                before["pending"][0]["state"],
                if claimed { "dispatched" } else { "reserved" }
            );
            assert!(!before.to_string().contains("已核对本页"));
            let result = hub.core().progress(g.client, &lease, Some(id)).unwrap();
            assert_eq!(result["cancelled"], true);
            assert_eq!(result["state"], if claimed { "review" } else { "blocked" });
            assert!(reply.try_recv().unwrap().is_err());
            if let Some(token) = permit {
                assert!(token.claim().is_err());
            }
            assert_eq!(hub.reconcile_note(id, TARGET), claimed);
            let later = hub.core().progress(g.client, &lease, Some(id)).unwrap();
            assert_eq!(later["cancelled"], false);
            assert_eq!(
                later["state"],
                if claimed { "completed" } else { "blocked" }
            );
            hub.revoke(TARGET.tab);
            assert!(hub.core().progress(g.client, &lease, None).is_err());
        }
    }
    #[test]
    fn approving_a_note_without_reserving_a_write_cannot_dispatch() {
        let (mut hub, g) = session();
        let mut reply = hub
            .core()
            .queue(
                g.client,
                "no-db".into(),
                &g.lease.to_string(),
                Some("no-commit".into()),
                AgentAction::Note {
                    body: "未获写入许可".into(),
                },
            )
            .unwrap();
        let req = hub.poll().unwrap();
        hub.approve(&req).unwrap();
        assert!(
            hub.dispatch(req, Some(TARGET), |_| panic!("missing reservation"))
                .is_err()
        );
        assert!(reply.try_recv().unwrap().is_err());
        assert_eq!(hub.audit().last().unwrap().effect, Effect::Blocked);
    }
    #[test]
    fn revoke_before_database_claim_stops_writer() {
        let (mut hub, g) = session();
        let (mut reply, token, id) = reserve(&mut hub, g);
        hub.revoke(g.target.tab);
        assert!(token.claim().is_err());
        assert!(reply.try_recv().unwrap().is_err());
        assert_eq!(hub.audit().last().unwrap().effect, Effect::Blocked);
        assert!(!hub.complete(id, Some(TARGET), Ok(json!({"ok":true}))));
        assert!(!hub.reconcile_note(id, TARGET));
    }
    #[test]
    fn drop_after_database_claim_is_uncertain_not_replayed() {
        let (mut hub, g) = session();
        let (_reply, token, id) = reserve(&mut hub, g);
        token.claim().unwrap();
        hub.core().disconnect(g.client);
        assert_eq!(hub.audit().last().unwrap().effect, Effect::Uncertain);
        assert!(!hub.complete(id, Some(TARGET), Ok(json!({"ok":true}))));
        assert!(!hub.reconcile_note(
            id,
            Target {
                document: 999,
                ..TARGET
            }
        ));
        assert!(!hub.reconcile_page(id, TARGET, "result", &json!({"ok":true})));
        assert!(hub.reconcile_note(id, TARGET));
        assert!(!hub.reconcile_note(id, TARGET));
        assert!(hub.grants().is_empty());
        assert_eq!(hub.audit().last().unwrap().effect, Effect::Completed);
    }
    #[test]
    fn controls_follow_each_visible_application_not_just_the_connected_process() {
        let mut hub = AgentHub::default();
        let client = hub.core().connect(10, "fixture".into(), [1; 32]).unwrap();
        hub.core().identify(client, "待识别");
        let original = hub.pending()[0].offer;
        hub.core().request_access(client, Some("任务一")).unwrap();
        let named = hub.pending()[0].offer;
        assert!(hub.is_pending(named));
        assert!(!hub.is_pending(original));
        hub.core().identify(client, "另一个名称");
        hub.core().request_access(client, Some("任务一")).unwrap();
        assert_eq!(hub.pending()[0].offer, named);
        assert_eq!(hub.pending()[0].name, "待识别");
        hub.core().release(client);
        hub.core().request_access(client, Some("任务二")).unwrap();
        let next = hub.pending()[0].offer;
        assert_ne!(next, named);
        let p = AgentPolicy::interactive();
        assert!(hub.prepare_grant(original, TARGET, p, 90).is_err());
        assert!(hub.prepare_grant(named, TARGET, p, 90).is_err());
        hub.reject(named);
        assert!(hub.is_pending(next));
        let readonly = AgentPolicy::default();
        let g = hub.prepare_grant(next, TARGET, readonly, 30).unwrap();
        assert_eq!(g.client, client);
        assert!(!g.write);
        hub.reject(next);
        assert!(hub.core().request_access(client, Some("任务三")).is_err());
        assert!(hub.core().request_access(client, None).is_err());
        hub.confirm_grant(g).unwrap();
        hub.core().request_access(client, Some("任务二")).unwrap();
        assert!(hub.core().request_access(client, Some("任务三")).is_err());
        assert_eq!(hub.client(client).unwrap().goal.as_deref(), Some("任务二"));
        assert_eq!(hub.policy(g), Some(readonly));
        assert!(!hub.is_pending(next));
    }
    #[test]
    fn browser_requires_exact_ack_and_immutable_permissions() {
        let mut hub = AgentHub::default();
        let client = hub.core().connect(10, "fixture".into(), [1; 32]).unwrap();
        hub.core().identify(client, "fixture");
        assert!(
            hub.core()
                .request_access(client, Some("https://secret.invalid"))
                .is_err()
        );
        hub.core()
            .request_access(client, Some("核对测试页面"))
            .unwrap();
        assert!(hub.core().request_access(client, Some("替换任务")).is_err());
        let p = AgentPolicy {
            fill: true,
            ..AgentPolicy::default()
        };
        let offer = hub.pending()[0].offer;
        let g = hub.prepare_grant(offer, TARGET, p, 30).unwrap();
        let lease = g.lease.to_string();
        assert!(!hub.is_pending(offer));
        assert_eq!(hub.core().status(client).unwrap()["state"], "confirming");
        assert!(
            hub.core()
                .queue(client, "pre".into(), &lease, None, AgentAction::Observe)
                .is_err()
        );
        assert!(
            hub.confirm_grant(Grant {
                lease: g.lease - 1,
                ..g
            })
            .is_err()
        );
        assert!(hub.grants().is_empty());
        hub.confirm_grant(g).unwrap();
        assert!(hub.confirm_grant(g).is_err());
        assert_eq!(hub.policy(g), Some(p));
        for forbidden in [
            AgentAction::Note {
                body: "test".into(),
            },
            AgentAction::Scroll { dx: 0, dy: 1 },
            AgentAction::Click {
                element: "e0".into(),
            },
        ] {
            assert!(
                hub.core()
                    .queue(
                        client,
                        "denied".into(),
                        &lease,
                        Some("no-rights".into()),
                        forbidden
                    )
                    .is_err()
            );
        }
        let fill = AgentAction::Fill {
            element: "e0".into(),
            text: "fixture".into(),
        };
        let mut unknown = hub
            .core()
            .queue(
                client,
                "bad".into(),
                &lease,
                Some("unknown-target".into()),
                fill.clone(),
            )
            .unwrap();
        let r = hub.poll().unwrap();
        assert!(
            hub.dispatch(r, Some(TARGET), |_| panic!("unknown field reached page"))
                .is_err()
        );
        assert!(unknown.try_recv().unwrap().is_err());
        let _read = hub
            .core()
            .queue(client, "view".into(), &lease, None, AgentAction::Observe)
            .unwrap();
        let r = hub.poll().unwrap();
        let id = r.id;
        hub.dispatch(r, Some(TARGET), |_| Ok(None)).unwrap();
        assert!(hub.complete_page(
            id,
            Some(TARGET),
            "observe",
            Ok(json!({"ok":true,
            "elements":[{"element":"e0","type":"text","tag":"input","label":"姓名"}]}))
        ));
        let mut write = hub
            .core()
            .queue(
                client,
                "write".into(),
                &lease,
                Some("known-target".into()),
                fill.clone(),
            )
            .unwrap();
        let r = hub.poll().unwrap();
        let id = r.id;
        hub.dispatch(r, Some(TARGET), |_| Ok(None)).unwrap();
        assert!(hub.core().cancel_rpc(client, "write"));
        assert!(write.try_recv().unwrap().is_err());
        assert!(!hub.reconcile_page(id, TARGET, "result", &json!({"ok":true,"element":"other"})));
        assert!(!hub.reconcile_page(id, TARGET, "observe", &json!({"ok":true,"element":"e0"})));
        assert!(!hub.reconcile_note(id, TARGET));
        assert!(hub.reconcile_page(id, TARGET, "result", &json!({"ok":true,"element":"e0"})));
        assert!(!hub.reconcile_page(id, TARGET, "result", &json!({"ok":true,"element":"e0"})));
        let mut same = hub
            .core()
            .queue(
                client,
                "again".into(),
                &lease,
                Some("known-target".into()),
                fill.clone(),
            )
            .unwrap();
        assert_eq!(same.try_recv().unwrap().unwrap()["already_completed"], true);
        let _retry = hub
            .core()
            .queue(
                client,
                "reuse".into(),
                &lease,
                Some("reuse-reference".into()),
                fill,
            )
            .unwrap();
        let r = hub.poll().unwrap();
        assert!(
            hub.dispatch(r, Some(TARGET), |_| panic!("reused field reached page"))
                .is_err()
        );
    }
    #[test]
    fn metadata_and_wait_are_local_serial_and_revocable() {
        let (mut hub, g) = session();
        let lease = g.lease.to_string();
        let client = g.client;
        for ms in [0, 10001] {
            assert!(
                hub.core()
                    .queue(
                        client,
                        "bad".into(),
                        &lease,
                        None,
                        AgentAction::Wait { milliseconds: ms }
                    )
                    .is_err()
            );
        }
        let mut wait = hub
            .core()
            .queue(
                client,
                "wait".into(),
                &lease,
                None,
                AgentAction::Wait {
                    milliseconds: 10000,
                },
            )
            .unwrap();
        let mut tabs = hub
            .core()
            .queue(client, "tabs".into(), &lease, None, AgentAction::Tabs)
            .unwrap();
        assert!(hub.poll().is_none());
        assert!(hub.core().cancel_rpc(client, "wait"));
        assert!(wait.try_recv().unwrap().is_err());
        let r = hub.poll().unwrap();
        hub.dispatch(r, Some(TARGET), |_| panic!("metadata reached renderer"))
            .unwrap();
        let packet = tabs.try_recv().unwrap().unwrap();
        let rows = packet["tabs"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["tab"], "3");
        assert!(rows[0].get("url").is_none());
        let mut tasks = hub
            .core()
            .queue(client, "tasks".into(), &lease, None, AgentAction::Tasks)
            .unwrap();
        let r = hub.poll().unwrap();
        hub.dispatch(r, Some(TARGET), |_| panic!("tasks reached renderer"))
            .unwrap();
        let history = tasks.try_recv().unwrap().unwrap();
        assert_eq!(history["recent"][1]["state"], "completed");
        assert!(!history.to_string().contains(&lease));
        let mut delayed = hub
            .core()
            .queue(
                client,
                "delayed".into(),
                &lease,
                None,
                AgentAction::Wait {
                    milliseconds: 10000,
                },
            )
            .unwrap();
        hub.core().work.values_mut().next().unwrap().ready = Instant::now();
        let r = hub.poll().unwrap();
        hub.revoke(TARGET.tab);
        assert!(
            hub.dispatch(r, Some(TARGET), |_| panic!("after revoke"))
                .is_err()
        );
        assert!(delayed.try_recv().unwrap().is_err());
    }
    #[test]
    fn click_label_is_lease_scoped_and_consumed_once() {
        let (mut hub, g) = session();
        let lease = g.lease.to_string();
        let _observe = hub
            .core()
            .queue(g.client, "view".into(), &lease, None, AgentAction::Observe)
            .unwrap();
        let req = hub.poll().unwrap();
        let id = req.id;
        hub.dispatch(req, Some(TARGET), |_| Ok(None)).unwrap();
        assert!(hub.complete_page(
            id,
            Some(TARGET),
            "observe",
            Ok(json!({"ok":true,
            "elements":[{"tag":"button","type":"button","label":"查看摘要","element":"d4e1"}]}))
        ));
        for i in 1..=2 {
            let _reply = hub
                .core()
                .queue(
                    g.client,
                    format!("click-{i}"),
                    &lease,
                    Some(format!("button-trial-{i}")),
                    AgentAction::Click {
                        element: "d4e1".into(),
                    },
                )
                .unwrap();
            let r = hub.poll().unwrap();
            let request = r.id;
            if i == 1 {
                assert_eq!(hub.button_label(&r).as_deref(), Some("查看摘要"));
                hub.approve(&r).unwrap();
                hub.dispatch(r, Some(TARGET), |_| Ok(None)).unwrap();
                hub.complete_page(
                    request,
                    Some(TARGET),
                    "result",
                    Ok(json!({"ok":true,"element":"d4e1"})),
                );
                assert_eq!(hub.audit().last().unwrap().effect, Effect::Completed);
            } else {
                assert!(hub.button_label(&r).is_none());
                assert!(hub.approve(&r).is_err());
            }
        }
    }
    #[test]
    fn page_event_must_match_authorized_operation() {
        let (mut hub, g) = session();
        let mut rx = hub
            .core()
            .queue(
                g.client,
                "view".into(),
                &g.lease.to_string(),
                None,
                AgentAction::Observe,
            )
            .unwrap();
        let req = hub.poll().unwrap();
        let id = req.id;
        hub.dispatch(req, Some(TARGET), |_| Ok(None)).unwrap();
        hub.complete_page(
            id,
            Some(TARGET),
            "capture",
            Ok(json!({"ok":true,"text":"unrelated"})),
        );
        assert!(rx.try_recv().unwrap().is_err());
        assert_eq!(hub.audit().last().unwrap().effect, Effect::Blocked);
    }
    #[test]
    fn local_export_and_status_are_scoped() {
        let md = AgentAction::Markdown {
            body: "合成文字".into(),
        };
        assert!(!AgentPolicy::interactive().permits(&md));
        assert!(!AgentPolicy::interactive().permits(&AgentAction::DownloadStatus));
        let (mut hub, g) = delegated(AgentPolicy {
            markdown: true,
            download: true,
            ..Default::default()
        });
        let lease = g.lease.to_string();
        let _rx = hub
            .core()
            .queue(
                g.client,
                "id".into(),
                &lease,
                Some("markdown-001".into()),
                md.clone(),
            )
            .unwrap();
        let r = hub.poll().unwrap();
        assert!(r.requires_confirmation() && hub.markdown_permit(&r).is_err());
        hub.approve(&r).unwrap();
        let permit = hub.markdown_permit(&r).unwrap();
        assert!(hub.markdown_permit(&r).is_err());
        hub.dispatch(r, Some(TARGET), |_| Ok(None)).unwrap();
        hub.revoke(TARGET.tab);
        assert!(permit.claim().is_err());
        assert!(
            sanitize(
                &AgentAction::DownloadStatus,
                json!({"ok":true,"phase":"https://leak.invalid"})
            )
            .is_err()
        );
        assert_eq!(
            sanitize(
                &AgentAction::DownloadStatus,
                json!({"ok":true,"phase":"running","path":"secret"})
            )
            .unwrap(),
            json!({"ok":true,"phase":"running"})
        );
        assert_eq!(
            sanitize(&md, json!({"ok":true,"body":"secret"})).unwrap(),
            json!({"ok":true,"state":"saved_markdown"})
        );
    }
    #[test]
    fn organize_needs_an_explicit_grant_and_a_final_decision() {
        let action = |task: &str| AgentAction::Organize { task: task.into() };
        assert!(action("close_all").validate().is_err());
        assert!(!AgentPolicy::interactive().permits(&action("first")));
        let (mut hub, g) = delegated(AgentPolicy {
            organize: true,
            ..Default::default()
        });
        let lease = g.lease.to_string();
        let mut rx = hub
            .core()
            .queue(
                g.client,
                "id".into(),
                &lease,
                Some("organize-001".into()),
                action("bookmarked"),
            )
            .unwrap();
        let req = hub.poll().unwrap();
        assert!(req.requires_confirmation());
        hub.approve(&req).unwrap();
        hub.dispatch(req, Some(TARGET), |_| {
            Ok(Some(
                json!({"ok":true,"saved":true,"title":"must not leave","url":"private"}),
            ))
        })
        .unwrap();
        assert_eq!(
            rx.try_recv().unwrap().unwrap(),
            json!({"ok":true,"saved":true})
        );
        let _rx = hub
            .core()
            .queue(
                g.client,
                "id2".into(),
                &lease,
                Some("organize-002".into()),
                action("workspace"),
            )
            .unwrap();
        let req = hub.poll().unwrap();
        assert!(
            hub.dispatch(req, Some(TARGET), |_| panic!("unconfirmed dispatch"))
                .is_err()
        );
    }
    #[test]
    fn transfer_expires_old_access_and_checks_scope_and_renderer() {
        let (mut hub, g) = delegated(AgentPolicy::default());
        let to = Target {
            tab: TARGET.tab + 1,
            ..TARGET
        };
        assert!(
            hub.transfer_offer(
                g.client,
                g.lease,
                TARGET,
                Target {
                    environment: to.environment + 1,
                    ..to
                }
            )
            .is_err()
        );
        assert!(
            hub.transfer_offer(g.client, g.lease + 1, TARGET, to)
                .is_err()
        );
        let offer = hub.transfer_offer(g.client, g.lease, TARGET, to).unwrap();
        assert!(hub.grants().is_empty());
        let next = hub
            .prepare_grant(offer, to, AgentPolicy::default(), 30)
            .unwrap();
        assert!(!next.write && next.lease != g.lease && hub.grants().is_empty());
        hub.confirm_grant(next).unwrap();
        assert_eq!(hub.grants()[0].target, to);
        assert!(hub.transfer_offer(g.client, g.lease, TARGET, to).is_err());
        assert!(
            sanitize(
                &AgentAction::Advance,
                json!({"accepted":true,"text":"secret"})
            )
            .unwrap()
            .get("text")
            .is_none()
        );
        hub.revoke(to.tab);
        assert!(hub.grants().is_empty());
    }
    fn delegated(policy: AgentPolicy) -> (AgentHub, Grant) {
        let mut hub = AgentHub::default();
        let client = hub
            .core()
            .connect(789, "lab-client".into(), [8; 32])
            .unwrap();
        hub.core().identify(client, "lab-client");
        let grant = hub.prepare_grant(client, TARGET, policy, 90).unwrap();
        hub.confirm_grant(grant).unwrap();
        (hub, grant)
    }
    fn observe_link(hub: &mut AgentHub, g: Grant) -> String {
        let mut rx = hub
            .core()
            .queue(
                g.client,
                "obs".into(),
                &g.lease.to_string(),
                None,
                AgentAction::Observe,
            )
            .unwrap();
        let r = hub.poll().unwrap();
        let id = r.id;
        hub.dispatch(r, Some(TARGET), |_| Ok(None)).unwrap();
        assert!(hub.complete_page(
            id,
            Some(TARGET),
            "observe",
            Ok(json!({
                "ok":true,"url":"https://sample.invalid/current","elements":[],
                "links":[{"title":"One","url":"https://sample.invalid/first"},
                    {"title":"query","url":"https://sample.invalid/next?hidden=1"},
                    {"title":"other","url":"https://other.invalid/first"},
                    {"title":"logout","url":"https://sample.invalid/logout"}],
                "tables":[[["approved","token=hideThis"]]]
            }))
        ));
        let v = rx.try_recv().unwrap().unwrap();
        assert_eq!(v["links"].as_array().unwrap().len(), 1);
        assert_eq!(v["tables"][0][0][0], "approved");
        assert!(!v.to_string().contains("hideThis"));
        assert_eq!(v["links"][0]["url"], "https://sample.invalid/first");
        v["links"][0]["link"].as_str().unwrap().to_string()
    }
    #[test]
    fn classify_needs_an_explicit_policy_a_valid_label_and_a_single_commit() {
        let label = |s: &str| AgentAction::Classify { folder: s.into() };
        for bad in [
            "",
            "---",
            "私人/目录",
            "prefix\\name",
            " 移动",
            "移动 ",
            "a\u{202e}b",
            "..",
            "a\nb",
            "a:b",
            &"长".repeat(25),
        ] {
            assert!(label(bad).validate().is_err());
        }
        let (mut normal, g) = delegated(AgentPolicy::interactive());
        assert!(
            normal
                .core()
                .queue(
                    g.client,
                    "default".into(),
                    &g.lease.to_string(),
                    Some("move-item01".into()),
                    label("周末阅读")
                )
                .is_err()
        );
        assert!(normal.poll().is_none());
        let (mut hub, g) = delegated(AgentPolicy {
            classify: true,
            ..AgentPolicy::default()
        });
        let lease = g.lease.to_string();
        let mut response = hub
            .core()
            .queue(
                g.client,
                "new".into(),
                &lease,
                Some("move-item02".into()),
                label("周末阅读 2026"),
            )
            .unwrap();
        let req = hub.poll().unwrap();
        assert!(req.requires_confirmation() && req.action.writes());
        assert!(hub.bookmark_permit(&req).is_err());
        hub.approve(&req).unwrap();
        assert!(hub.note_permit(&req).is_err());
        let permit = hub.bookmark_permit(&req).unwrap();
        assert!(hub.bookmark_permit(&req).is_err());
        let id = req.id;
        hub.dispatch(req, Some(TARGET), |_| Ok(None)).unwrap();
        permit.claim().unwrap();
        assert!(hub.complete(
            id,
            Some(TARGET),
            Ok(json!({"ok":true,"title":"omit","url":"omit","folder":"omit"}))
        ));
        assert_eq!(response.try_recv().unwrap().unwrap(), json!({"ok":true}));
        let mut duplicate = hub
            .core()
            .queue(
                g.client,
                "duplicate".into(),
                &lease,
                Some("move-item02".into()),
                label("周末阅读 2026"),
            )
            .unwrap();
        assert_eq!(
            duplicate.try_recv().unwrap().unwrap()["already_completed"],
            true
        );
        assert!(
            hub.core()
                .queue(
                    g.client,
                    "wrong".into(),
                    &lease,
                    Some("move-item02".into()),
                    label("改投")
                )
                .is_err()
        );
        assert!(hub.poll().is_none());
    }
    #[test]
    fn observed_links_are_single_use_and_do_not_grant_page_access() {
        let policy = AgentPolicy {
            open: true,
            ..AgentPolicy::default()
        };
        let (mut hub, g) = delegated(policy);
        let lease = g.lease.to_string();
        let old = observe_link(&mut hub, g);
        let link = observe_link(&mut hub, g);
        assert_ne!(old, link);
        assert!(
            hub.core()
                .queue(
                    g.client,
                    "raw".into(),
                    &lease,
                    Some("untrusted-url".into()),
                    AgentAction::Open {
                        link: "https://sample.invalid/first".into()
                    }
                )
                .is_err()
        );
        let _prior = hub
            .core()
            .queue(
                g.client,
                "prior".into(),
                &lease,
                Some("old-reference".into()),
                AgentAction::Open { link: old },
            )
            .unwrap();
        let req = hub.poll().unwrap();
        assert!(hub.approve(&req).is_err());
        assert!(
            hub.core()
                .queue(
                    g.client,
                    "pair".into(),
                    &lease,
                    Some("closed-by-default".into()),
                    AgentAction::Pair { link: link.clone() }
                )
                .is_err()
        );
        let op = Some("new-tab-synthetic".to_string());
        let mut reply = hub
            .core()
            .queue(
                g.client,
                "create".into(),
                &lease,
                op.clone(),
                AgentAction::Open { link: link.clone() },
            )
            .unwrap();
        let r = hub.poll().unwrap();
        assert!(r.requires_confirmation());
        assert_eq!(
            hub.link_destination(&r).as_deref(),
            Some("https://sample.invalid/first")
        );
        hub.approve(&r).unwrap();
        let mut count = 0;
        hub.dispatch(r, Some(TARGET), |_| {
            count += 1;
            Ok(Some(
                json!({"ok":true,"state":"created_background_tab","unrelated":"not returned"}),
            ))
        })
        .unwrap();
        let record = reply.try_recv().unwrap().unwrap();
        assert_eq!(record["new_page_authorized"], false);
        assert!(record.get("unrelated").is_none());
        let mut again = hub
            .core()
            .queue(
                g.client,
                "repeat".into(),
                &lease,
                op,
                AgentAction::Open { link: link.clone() },
            )
            .unwrap();
        assert_eq!(
            again.try_recv().unwrap().unwrap()["already_completed"],
            true
        );
        assert_eq!(count, 1);
        let _another = hub
            .core()
            .queue(
                g.client,
                "attempt".into(),
                &lease,
                Some("new-tab-redo".into()),
                AgentAction::Open { link },
            )
            .unwrap();
        let r = hub.poll().unwrap();
        assert!(hub.approve(&r).is_err());
        assert_eq!(hub.grants()[0].target, TARGET);
    }
    #[test]
    fn private_inputs_need_a_separate_permission_and_confirmation() {
        let (hub, g) = session();
        for action in [AgentAction::Screenshot, AgentAction::Material] {
            assert!(
                hub.core()
                    .queue(
                        g.client,
                        "forbidden".into(),
                        &g.lease.to_string(),
                        None,
                        action
                    )
                    .is_err()
            );
        }
        let (mut hub, g) = delegated(AgentPolicy {
            material: true,
            screenshot: true,
            ..AgentPolicy::default()
        });
        assert!(!g.write);
        let lease = g.lease.to_string();
        let _missing = hub
            .core()
            .queue(
                g.client,
                "shot".into(),
                &lease,
                None,
                AgentAction::Screenshot,
            )
            .unwrap();
        let r = hub.poll().unwrap();
        assert!(
            hub.dispatch(r, Some(TARGET), |_| panic!(
                "dispatched without user decision"
            ))
            .is_err()
        );
        let mut material = hub
            .core()
            .queue(g.client, "file".into(), &lease, None, AgentAction::Material)
            .unwrap();
        let r = hub.poll().unwrap();
        hub.approve(&r).unwrap();
        let id = r.id;
        hub.dispatch(r, Some(TARGET), |_| Ok(None)).unwrap();
        assert!(!hub.complete_page(id, Some(TARGET), "observe", Ok(json!({"text":"wrong"}))));
        hub.revoke(TARGET.tab);
        assert!(!hub.complete(id, Some(TARGET), Ok(json!({"text":"stale"}))));
        assert!(material.try_recv().unwrap().is_err());
        assert!(
            sanitize(
                &AgentAction::Material,
                json!({"text":"password=must-not-leave"})
            )
            .is_err()
        );
        assert!(sanitize(&AgentAction::Screenshot, json!({"png":"AAAA"})).is_err());
        assert_eq!(
            sanitize(
                &AgentAction::Material,
                json!({"text":"核对正文","cookie":"forbidden"})
            )
            .unwrap(),
            json!({"text":"核对正文"})
        );
    }
    #[test]
    fn navigation_and_download_are_drafts_and_cannot_be_replayed() {
        for download in [false, true] {
            let policy = AgentPolicy {
                download,
                navigate: !download,
                ..AgentPolicy::default()
            };
            let (mut hub, g) = delegated(policy);
            let link = observe_link(&mut hub, g);
            let action = if download {
                AgentAction::Download { link }
            } else {
                AgentAction::Navigate { link }
            };
            let lease = g.lease.to_string();
            let op = Some("local-draft-only".to_string());
            let mut reply = hub
                .core()
                .queue(
                    g.client,
                    "create".into(),
                    &lease,
                    op.clone(),
                    action.clone(),
                )
                .unwrap();
            let request = hub.poll().unwrap();
            assert!(request.requires_confirmation());
            hub.approve(&request).unwrap();
            hub.revoke(TARGET.tab);
            assert!(
                hub.dispatch(request, Some(TARGET), |_| panic!("ran a revoked draft"))
                    .is_err()
            );
            assert!(reply.try_recv().unwrap().is_err());
            assert_eq!(hub.audit().last().unwrap().effect, Effect::Blocked);
            assert!(sanitize(&action, json!({"ok":true,"state":"downloaded"})).is_err());
            let state = if download {
                "download_draft_only"
            } else {
                "navigation_draft_only"
            };
            let draft = sanitize(&action, json!({"ok":true,"state":state})).unwrap();
            assert_eq!(draft["state"], state);
        }
    }
}
