//! A policy's configured route, locally verified listener and CEF's applied
//! revision are independent facts. The only wire addresses are loopback proxies,
//! explicit direct, or the blocked state. New pages cannot skip this gate.
use crate::{
    model::*,
    navigation,
    runtime::{Core, flag, number, string},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use zhi_engine::{Command, Event};
use zhi_intelligence::Target;
mod operations;
mod panel;
mod service;
mod sockets;
mod source;
mod state;
mod system;
#[cfg(test)]
mod tests;
pub use panel::{NetAction, NetWindow, hint};

#[derive(Default, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Choice {
    #[default]
    Legacy,
    System,
    Direct,
    Pause,
    Local(String),
    Node(Id),
    Automatic(Id),
}
impl Choice {
    pub fn address(value: &str) -> Self {
        match value {
            "" => Self::Direct,
            "pause" => Self::Pause,
            _ => Self::Local(value.to_owned()),
        }
    }
    fn validate(&self) -> bool {
        match self {
            Self::Local(s) => !s.is_empty() && s != "pause" && valid_route(s),
            Self::Node(k) | Self::Automatic(k) => *k != 0,
            Self::Legacy => false,
            _ => true,
        }
    }
    fn key(&self) -> String {
        match self {
            Self::Local(a) => a.clone(),
            Self::Node(k) => format!("node/{k}"),
            Self::Automatic(k) => format!("auto/{k}"),
            _ => String::new(),
        }
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Binding {
    pub choice: Choice,
    // Older profiles wrote Direct even when the user never touched the route.
    #[serde(default)]
    pub direct_selected: bool,
    pub startup: bool,
    pub rules: Vec<NetworkRule>,
    pub use_rules: bool,
    pub favorites: HashSet<Id>,
    pub recent: Vec<String>,
    pub check_url: String,
    pub temporary_until: u64,
    pub previous: Option<Choice>,
}
impl Binding {
    pub fn from_address(s: &str) -> Self {
        Self {
            choice: Choice::address(s),
            direct_selected: s.is_empty(),
            ..Default::default()
        }
    }
    pub fn new_environment(s: &str) -> Self {
        if s.is_empty() {
            Self { choice: Choice::System, ..Default::default() }
        } else {
            Self::from_address(s)
        }
    }
    pub fn restore_default(&mut self, old: &str, pristine_daily: bool) -> Fallible {
        self.restore(old)?;
        if pristine_daily && old.is_empty() && self.choice == Choice::Direct
            && !self.direct_selected && !self.startup && self.rules.is_empty()
            && !self.use_rules && self.favorites.is_empty() && self.recent.is_empty()
            && self.check_url.is_empty() && self.temporary_until == 0 && self.previous.is_none()
        {
            self.choice = Choice::System;
        }
        Ok(())
    }
    pub fn managed(&self) -> bool {
        matches!(self.choice, Choice::Node(_) | Choice::Automatic(_))
            || self.use_rules && matches!(self.choice, Choice::Local(_))
    }
    pub fn needs_check(&self) -> bool {
        !matches!(self.choice, Choice::Direct)
    }
    pub fn offline_address(&self) -> String {
        match &self.choice {
            Choice::Direct => String::new(),
            Choice::Local(s) if !self.managed() => s.clone(),
            _ => "pause".into(),
        }
    }
    // Handle an expired lease before submitting any new route, including resume,
    // startup and completion of a delayed probe. No prior choice means offline.
    fn expire_if_due(&mut self, clock: u64) -> bool {
        if self.temporary_until == 0 || clock < self.temporary_until {
            return false;
        }
        self.temporary_until = 0;
        self.choice = self
            .previous
            .take()
            .filter(Choice::validate)
            .unwrap_or(Choice::Pause);
        true
    }
    pub fn restore(&mut self, old: &str) -> Fallible {
        if self.choice == Choice::Legacy {
            self.choice = Choice::address(old)
        }
        if !self.choice.validate()
            || self.previous.as_ref().is_some_and(|v| !v.validate())
            || !self.check_url.is_empty() && !probe_url(&self.check_url)
            || self.rules.len() > 1024
            || self.rules.iter().any(|r| !r.pattern.valid())
        {
            return Err("线路策略校验失败，未采用默认出口".into());
        }
        self.expire_if_due(now());
        Ok(())
    }
    fn match_rule(&self, domain: &str) -> Option<&NetworkRule> {
        (self.use_rules && self.managed())
            .then(|| self.rules.iter().find(|r| r.pattern.applies(domain)))
            .flatten()
    }
    fn estimate(&self, domain: &str) -> &'static str {
        if self.choice == Choice::Pause {
            return "暂停联网";
        }
        if self.choice == Choice::System {
            return "按 Windows 设置连接";
        }
        if self.choice == Choice::Direct {
            return "直连";
        }
        match self.match_rule(domain).map(|r| r.output) {
            Some(RouteRule::Direct) => "直连例外",
            Some(RouteRule::Block) => "阻断",
            _ => "经所选线路",
        }
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum RouteRule {
    Proxy,
    Direct,
    Block,
}
impl RouteRule {
    fn label(self) -> &'static str {
        match self {
            Self::Proxy => "走固定线路",
            Self::Direct => "允许直连",
            Self::Block => "阻止访问",
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Pattern {
    pub host: String,
    pub suffix: bool,
}
impl Pattern {
    fn new(text: &str) -> Fallible<Self> {
        let s = text.trim();
        let (host, suffix) = if let Some(t) = s.strip_prefix("*.") {
            (t, true)
        } else {
            (s, false)
        };
        let host = url::Host::parse(host)
            .map_err(|_| "请输入域名或 *.example.com")?
            .to_string()
            .to_ascii_lowercase();
        let choice = Self { host, suffix };
        if !choice.valid() {
            return Err("域名格式无效，不含协议、路径或端口".into());
        }
        Ok(choice)
    }
    fn valid(&self) -> bool {
        !self.host.is_empty()
            && self.host.len() <= 253
            && self.host.split('.').all(|s| {
                !s.is_empty()
                    && s.len() <= 63
                    && !s.starts_with('-')
                    && !s.ends_with('-')
                    && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
            && (!self.suffix
                || self.host.contains('.') && self.host.parse::<std::net::IpAddr>().is_err())
    }
    fn applies(&self, domain: &str) -> bool {
        let d = domain.trim_end_matches('.').to_ascii_lowercase();
        self.host == d
            || self.suffix
                && d.strip_suffix(&self.host)
                    .is_some_and(|rest| rest.ends_with('.'))
    }
    fn title(&self) -> String {
        if self.suffix {
            format!("*.{}", self.host)
        } else {
            self.host.clone()
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct NetworkRule {
    pub pattern: Pattern,
    pub output: RouteRule,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExternalRule {
    pub pattern: Pattern,
    pub workspace: Id,
    pub environment: Id,
}
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Catalog {
    pub sources: Vec<Source>,
    pub external: Vec<ExternalRule>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Source {
    pub id: Id,
    pub name: String,
    pub enabled: bool,
    pub automatic: bool,
    pub current: Edition,
    pub prior: Option<Edition>,
    pub scope: Id,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Edition {
    pub revision: String,
    pub chunks: usize,
    pub created: u64,
    pub remote: bool,
    pub nodes: Vec<Leaf>,
    pub groups: Vec<Cluster>,
    pub ignored: usize,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Leaf {
    pub id: Id,
    pub name: String,
    pub protocol: String,
    pub region: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Cluster {
    pub id: Id,
    pub name: String,
    pub members: Vec<Id>,
}
impl Catalog {
    pub fn external(&self, b: &Browser, domain: &str) -> Option<(usize, &ExternalRule)> {
        self.external.iter().enumerate().find(|(_, r)| {
            r.pattern.applies(domain)
                && b.space(r.workspace)
                    .is_some_and(|w| w.environment == r.environment)
                && b.env(r.environment).is_some_and(|e| !e.private)
        })
    }
    fn available(&self) -> impl Iterator<Item = &Source> {
        self.sources.iter().filter(|v| v.enabled)
    }
    fn leaf(&self, id: Id) -> Option<(&Source, &Leaf)> {
        self.available()
            .find_map(|s| s.current.nodes.iter().find(|v| v.id == id).map(|n| (s, n)))
    }
    fn cluster(&self, id: Id) -> Option<(&Source, &Cluster)> {
        self.available()
            .find_map(|s| s.current.groups.iter().find(|v| v.id == id).map(|g| (s, g)))
    }
    fn source(&self, choice: &Choice) -> Option<&Source> {
        match choice {
            Choice::Node(id) => self.leaf(*id).map(|v| v.0),
            Choice::Automatic(id) => self.cluster(*id).map(|v| v.0),
            _ => None,
        }
    }
    fn label(&self, e: &Environment, choice: &Choice) -> String {
        match choice {
            Choice::Legacy => "待核对".into(),
            Choice::System => "跟随系统".into(),
            Choice::Direct => "直连".into(),
            Choice::Pause => "暂停联网".into(),
            Choice::Local(s) => e
                .nodes
                .iter()
                .find(|v| &v.address == s)
                .map_or_else(|| s.clone(), |v| v.name.clone()),
            Choice::Node(k) => self.leaf(*k).map_or_else(
                || "原节点已停用或消失".into(),
                |(s, v)| format!("{} · {}", s.name, v.name),
            ),
            Choice::Automatic(k) => self.cluster(*k).map_or_else(
                || "策略组不可用".into(),
                |(s, v)| format!("{} · {}（自动）", s.name, v.name),
            ),
        }
    }
    pub fn validate(&self) -> Fallible {
        if self.sources.len() > 32
            || self.external.len() > 1024
            || self.external.iter().any(|r| !r.pattern.valid())
        {
            return Err("订阅或外部链接规则超出可核对范围".into());
        }
        let mut ids = HashSet::new();
        for s in &self.sources {
            if !ids.insert(s.id) || s.id == 0 || !source::displayable(&s.name) {
                return Err("订阅来源标识重复或名称无效".into());
            }
            for edition in std::iter::once(&s.current).chain(&s.prior) {
                if edition.revision.len() != 32
                    || !edition.revision.bytes().all(|b| b.is_ascii_hexdigit())
                    || !(1..=64).contains(&edition.chunks)
                    || !(1..=4096).contains(&edition.nodes.len())
                    || edition.groups.len() > 257
                {
                    return Err("订阅版本信息无效，原件保留".into());
                }
                let leaves: HashSet<_> = edition.nodes.iter().map(|v| v.id).collect();
                if leaves.len() != edition.nodes.len()
                    || edition
                        .nodes
                        .iter()
                        .any(|n| n.id == 0 || !source::displayable(&n.name))
                    || edition.groups.iter().any(|g| {
                        g.id == 0
                            || !source::displayable(&g.name)
                            || g.members.is_empty()
                            || g.members.len() > 4096
                            || g.members.iter().any(|id| !leaves.contains(id))
                    })
                {
                    return Err("节点标识或策略组引用无效".into());
                }
            }
            if s.current
                .nodes
                .iter()
                .map(|n| n.id)
                .chain(s.current.groups.iter().map(|g| g.id))
                .any(|i| !ids.insert(i))
            {
                return Err("节点标识冲突，未切换订阅".into());
            }
        }
        Ok(())
    }
}
fn probe_url(s: &str) -> bool {
    s.len() <= 512
        && url::Url::parse(s).is_ok_and(|u| {
            u.has_host()
                && u.username().is_empty()
                && u.password().is_none()
                && u.fragment().is_none()
                && u.query().is_none()
                && (u.scheme() == "https"
                    || u.scheme() == "http" && u.host_str() == Some("127.0.0.1"))
        })
}
fn elapsed(value: u64) -> String {
    if value == 0 {
        return "尚未确认".into();
    }
    let age = now().saturating_sub(value) / 1000;
    if age < 60 {
        "刚才".into()
    } else if age < 3600 {
        format!("{} 分钟前", age / 60)
    } else if age < 86400 {
        format!("{} 小时前", age / 3600)
    } else {
        format!("{} 天前", age / 86400)
    }
}
fn affected(b: &Browser, env: Id) -> Vec<Id> {
    b.workspaces
        .iter()
        .filter(|w| w.environment == env || b.in_space(w.id).any(|t| t.environment == env))
        .map(|w| w.id)
        .collect()
}

#[derive(Default, Clone)]
struct Cancel(Arc<AtomicBool>);
impl Cancel {
    fn stop(&self) {
        self.0.store(true, Ordering::Release);
    }
    fn stopped(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
    fn check(&self) -> Fallible {
        if self.stopped() {
            Err("操作已取消".into())
        } else {
            Ok(())
        }
    }
    fn pause(&self, n: u32) -> bool {
        for _ in 0..n {
            if self.stopped() {
                return false;
            }
            thread::sleep(Duration::from_millis(100))
        }
        !self.stopped()
    }
}
#[derive(Default, PartialEq, Eq, Clone, Copy)]
enum Phase {
    #[default]
    Idle,
    Quiescing,
    Starting,
    Waiting,
    Ready,
    Fault,
    Paused,
}
impl Phase {
    fn pending(self) -> bool {
        matches!(self, Self::Starting | Self::Quiescing | Self::Waiting)
    }
    fn text(self) -> &'static str {
        match self {
            Self::Idle => "尚未启动",
            Self::Quiescing => "等待旧连接关闭",
            Self::Starting => "核对服务",
            Self::Waiting => "等待内核",
            Self::Ready => "已应用",
            Self::Fault => "未通过",
            Self::Paused => "已暂停",
        }
    }
}
#[derive(Default, PartialEq, Eq, Clone)]
struct Health {
    child: Option<u32>,
    leaf: Option<Id>,
    active: usize,
    down: u64,
    up: u64,
    seen: HashMap<String, String>,
}
struct Live {
    key: Id,
    phase: Phase,
    start: Instant,
    stop: Cancel,
    health: Health,
    before: String,
    reason: String,
    events: VecDeque<(u64, String)>,
    exit: Option<(String, u64)>,
    probes: HashMap<String, (Option<u32>, u64)>,
}
impl Default for Live {
    fn default() -> Self {
        Self {
            key: 0,
            phase: Phase::Idle,
            start: Instant::now(),
            stop: Cancel::default(),
            health: Health::default(),
            before: String::new(),
            reason: String::new(),
            events: VecDeque::new(),
            exit: None,
            probes: HashMap::new(),
        }
    }
}
impl Live {
    fn mark(&mut self, phase: Phase, text: &str) {
        self.start = Instant::now();
        self.phase = phase;
        self.events.push_front((now(), text.into()));
        self.events.truncate(16)
    }
}
struct Operation {
    env: Id,
    window: Id,
    revision: u64,
    stop: Cancel,
    kind: OperationKind,
    started: Instant,
}
enum OperationKind {
    Import {
        source: Id,
        name: String,
        original: Option<String>,
    },
    Exit,
    Measure {
        total: usize,
        done: usize,
    },
}
enum Signal {
    Windows(Fallible<system::Settings>),
    Listener(Id, Id, Fallible<(String, Health)>),
    Alive(Id, Id, Health),
    Imported(Id, Fallible<Edition>),
    Exit(Id, Fallible<String>),
    Timing(Id, String, Option<u32>),
    Finished(Id, Fallible),
    StorageWarning,
}
enum Work {
    Local(String),
    Service {
        plan: Binding,
        src: Option<Box<Source>>,
    },
}
struct Retire {
    after: Id,
    id: Id,
    edition: Edition,
}
pub struct Network {
    windows: Option<Fallible<system::Settings>>,
    watching: bool,
    sockets: HashMap<Id, sockets::Gate>,
    live: HashMap<Id, Live>,
    pending: HashMap<Id, Operation>,
    last_refresh: HashMap<Id, u64>,
    retired: Vec<Retire>,
    recheck: u64,
    stop: Cancel,
    workers: Vec<thread::JoinHandle<()>>,
    tx: mpsc::Sender<Signal>,
    rx: mpsc::Receiver<Signal>,
    last_motion: Instant,
    last_tick: u64,
    status: HashMap<Id, String>,
}
impl Default for Network {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            windows: None,
            watching: false,
            sockets: HashMap::new(),
            live: HashMap::new(),
            pending: HashMap::new(),
            last_refresh: HashMap::new(),
            retired: vec![],
            recheck: now(),
            stop: Cancel::default(),
            workers: vec![],
            tx,
            rx,
            last_motion: Instant::now(),
            last_tick: now(),
            status: HashMap::new(),
        }
    }
}
impl Network {
    pub fn managed_processes(&self) -> HashMap<u32, Id> {
        self.live
            .iter()
            .filter_map(|(&env, v)| Some((v.health.child?, env)))
            .collect()
    }
    fn phase(&self, id: Id) -> Phase {
        self.live.get(&id).map_or(Phase::Idle, |l| l.phase)
    }
    fn spawn(&mut self, job: impl FnOnce(mpsc::Sender<Signal>) + Send + 'static) -> Fallible {
        self.workers.retain(|t| !t.is_finished());
        if self.workers.len() >= 40 {
            return Err("本机线路与检测任务较多，请稍后重试".into());
        }
        let tx = self.tx.clone();
        self.workers.push(
            thread::Builder::new()
                .name("zhi-network".into())
                .spawn(move || job(tx))
                .map_err(|_| "无法建立线路任务")?,
        );
        Ok(())
    }
    fn stop_env(&mut self, env: Id) {
        self.sockets.remove(&env);
        if let Some(s) = self.live.get_mut(&env) {
            s.stop.stop()
        }
        for op in self.pending.values().filter(|v| v.env == env) {
            op.stop.stop()
        }
    }
    pub fn release(&mut self, env: Id) {
        self.stop_env(env);
        self.live.remove(&env);
        self.status.remove(&env);
    }
    pub fn shutdown(&mut self) {
        self.sockets.clear();
        self.stop.stop();
        for l in self.live.values() {
            l.stop.stop()
        }
        for v in self.pending.values() {
            v.stop.stop()
        }
        for job in self.workers.drain(..) {
            let _ = job.join();
        }
    }
}
impl Drop for Network {
    fn drop(&mut self) {
        self.shutdown()
    }
}

#[cfg(feature = "qa")]
impl Core {
    pub fn network_snapshot(&self) -> serde_json::Value {
        serde_json::json!({
            "sources":self.b.network.sources.len(),
            "nodes":self.b.network.available().map(|s|s.current.nodes.len()).sum::<usize>(),
            "waiting":self.net.pending.len(),
            "routes":self.b.environments.iter().filter(|e|!e.private).map(|e|{
                let s=self.net.live.get(&e.id);
                serde_json::json!({"id":e.id,"revision":e.revision,"ready":e.ready(),"applied":e.applied,
                    "system":e.binding.choice==Choice::System,"proxied":e.ready()&&!e.proxy.is_empty(),
                    "pending":self.network_waiting(e.id),"fault":self.net.phase(e.id)==Phase::Fault,
                    "pid":s.and_then(|l|l.health.child),"samples":s.map_or(0,|v|v.probes.len()),
                    "channels":self.net.sockets.get(&e.id).map(|v|v.metrics()),"managed":e.binding.managed(),"has_exit":s.is_some_and(|v|v.exit.is_some())})
            }).collect::<Vec<_>>()
        })
    }
}

impl Core {
    pub fn route_brief(&self, env: &Environment) -> String {
        let key = env.binding.choice.key();
        let sample = self.net.live.get(&env.id).and_then(|s| s.probes.get(&key));
        let delay = sample.map_or_else(
            || "未测速".into(),
            |(ms, time)| {
                let v = ms.map_or_else(|| "未响应".to_owned(), |n| format!("{n} ms"));
                format!("{v} · {}", elapsed(*time))
            },
        );
        if env.ready() {
            format!("已核对 · {} · {delay}", elapsed(env.confirmed))
        } else {
            format!("{} · {delay}", self.net.phase(env.id).text())
        }
    }
}
