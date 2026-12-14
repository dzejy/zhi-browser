//! Research, services, personal rules and tasks share the host's Panel and
//! keyboard model. All effects retain the target captured by the opening
//! layer. No action here obtains authority from the active web view.
use crate::{
    model::{Fallible, Id, Provider, now},
    panel::{Panel, Tone},
    prefs::Tool,
    runtime::{Core, Purpose},
    shell::{Cx, Shell},
    storage::{Response, Update},
    ui::{Field, Intent, Layer, Sheet},
};
use gpui::Window;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::PathBuf,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};
use zhi_data::{Capture, Kind as RecordKind, LocalSecrets, Record, Scope};
use zhi_engine::PageAction;
use zhi_intelligence::{
    ActionTemplate, AiEvent, AiState, Candidate, Capability, ChatAccount, ChatLogin, Connection,
    Credential, Delivery, Destination, FeatureProof, Handoff, Kind, Material, Output, PendingProbe,
    Preferences, Preview, Probe, Protocol, Research, RoundKind, RoundPreview, Route, Study, Target,
};

mod activity;
mod compose;
mod index;
mod local;
mod memory;
mod output;
mod packages;
mod pictures;
pub(crate) use pictures::agent_png;
pub(crate) mod recheck;
mod services;
mod translate;

use LabAction as A;
fn cmd(a: A) -> Intent {
    Intent::Lab(a)
}
fn scope(t: Target) -> Scope {
    Scope {
        workspace: t.workspace,
        environment: t.environment,
    }
}
fn site_is(raw: &str, host: &str) -> bool {
    url::Url::parse(raw)
        .ok()
        .and_then(|url| {
            url.host_str()
                .and_then(|name| zhi_data::history_host(name).ok())
        })
        .is_some_and(|value| value == host)
}
fn short(text: &str, n: usize) -> String {
    let s = text.replace(['\n', '\r', '\t'], " ");
    if let Some((at, _)) = s.char_indices().nth(n) {
        format!("{}…", &s[..at])
    } else {
        s
    }
}
// Keep a generated disambiguator visible even on the narrowest host.
// A hand-entered name may itself contain "#", so use the real numeric
// identifier only when an automatic truncation would hide the suffix.
pub(crate) fn project_badge(label: &str, id: Id, limit: usize) -> String {
    if label.chars().count() <= limit {
        return short(label, limit);
    }
    let marker = format!(" #{id}");
    let name = label.strip_suffix(&marker).unwrap_or(label);
    let left = limit.saturating_sub(marker.len() + 1);
    if left == 0 {
        return format!("#{id}");
    }
    format!("{}{marker}", short(name, left))
}
#[cfg(test)]
#[test]
fn compact_identity_keeps_the_host_number() {
    assert_eq!(project_badge("日常", 1, 7), "日常");
    assert_eq!(project_badge("日常 #30", 30, 7), "日常 #30");
    assert_eq!(project_badge("个人浏览研究工作区 #30", 30, 7), "个人… #30");
    assert_eq!(project_badge("日常长名称 #31", 30, 7), "日常… #30");
    assert_eq!(project_badge("长名 #12345678", 12345678, 7), "#12345678");
}
fn clipped(s: &str, bytes: usize) -> &str {
    &s[..s.floor_char_boundary(bytes.min(s.len()))]
}
fn err(e: impl ToString) -> String {
    e.to_string()
}
fn number<T: std::str::FromStr>(s: &str, label: &str) -> Fallible<T> {
    s.trim().parse().map_err(|_| format!("请核对{label}"))
}
fn control(label: &str, a: A, chosen: bool) -> (&str, Intent, bool) {
    (label, cmd(a), chosen)
}

pub fn hint(id: u8) -> &'static str {
    match id {
        0 => "动作名称或规则名称",
        1 => "说明或提示词",
        2 => "条件或网站域名",
        3 => "规则值",
        4 => "优先级",
        5 => "时间间隔（分钟）",
        6 => "任务目标",
        7 => "需要核对的内容",
        8 => "输出上限（令牌）",
        9 => "输入上限（字符）",
        10 => "连接超时（秒）",
        11 => "温度 0 到 1，留空使用默认值",
        12 => "左、上、宽、高（百分比）",
        13 => "本地文件绝对路径",
        14 => "任务名称",
        15 => "最大请求数",
        16 => "检索标题或正文",
        17 => "下一步",
        18 => "阻塞或风险",
        19 => "产物与证据",
        20 => "动作图标",
        21 => "简要说明",
        22 => "快捷键",
        23 => "规则名称",
        24 => "执行时间或周期",
        25 => "追问或复核条件",
        26 => "主要结论",
        27 => "尚未确定的结论",
        28 => "文件扩展名，如 pdf",
        29 => "起始标识文字，留空比较正文",
        30 => "结束标识文字，留空至文末",
        31 => "忽略含这些文字的行，用 | 分隔",
        32 => "静默开始时间",
        33 => "静默结束时间",
        34 => "目标语言",
        35 => "命令链名称",
        36 => "第一个网址",
        37 => "第二个网址，可留空",
        38 => "AI 网页名称",
        39 => "HTTPS 网址，不含账号、参数或片段",
        40 => "在本次授权的记忆里查找，最多 120 字",
        41 => "新文件的完整本机路径",
        _ => "输入内容",
    }
}

/// Per-window shallow navigation. Closing a layer drops no work; changing
/// targets creates a different draft, without reassigning its sources.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct Key {
    window: Id,
    target: Target,
}
impl Key {
    fn new(window: Id, l: &Layer) -> Self {
        Self {
            window,
            target: l.target,
        }
    }
    fn scope(self) -> Scope {
        scope(self.target)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Section {
    #[default]
    Home,
    Recall,
    Materials,
    Packet,
    Delta,
    Templates,
    QuickActions,
    EditTemplate(usize),
    Services,
    Packages,
    PackageDetails(zhi_intelligence::packages::Package),
    PackageReview(Id),
    EditService,
    Service(Id),
    Subscription,
    Websites,
    WebsiteSetup(Option<(Id, u64)>),
    ForgetKey(Id),
    ConfirmRemove(Id),
    ConfirmLogout(Id),
    Review,
    Source(usize),
    Answer(Id, usize),
    Compare(Id, usize),
    Parallel(Id, usize, [usize; 2]),
    Citations(Id, usize),
    Generated(Id, Option<usize>),
    Evidence(Id, usize, usize),
    Original(Id, usize),
    Brief(Id),
    Publish(Id),
    Saved(Id),
    Translate,
    RawTranslation(Id),
    Tasks,
    Rules,
    RuleEdit,
    RuleTrial,
    RuleImport,
    RuleHits,
    RuleReading,
    Watches,
    WatchNew,
    WatchPreview,
    WatchDetail(Id),
    WatchText(Id, u8),
    Workflows,
    ChainEdit,
    ChainTrial,
    ChainStatus(Id),
    FlowReport(bool),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadMode {
    Page,
    Selection,
    Tables,
    Screen,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LabAction {
    Agent(crate::control::Choice),
    Package(packages::Action),
    Index(index::Action),
    Reopen,
    Quick(Target, Option<(usize, u64)>),
    Question(Id, bool),
    Overview,
    Go(Section),
    Back,
    Clear,
    NewChat,
    Compose,
    Provider(services::ProviderAction),
    Draft(compose::DraftAction),
    Local(local::Action),
    Result(output::OutputAction),
    Activity(activity::ActivityAction),
    Translate(translate::TranslateAction),
    Confirm(Id),
    CancelPreview,
    Cancel(Id),
    CancelRead(Id),
    StopAll,
}

struct ReadingPosition {
    section: Section,
    scroll: f32,
    source_page: usize,
    output_page: usize,
}
#[derive(Default)]
pub struct LabWindow {
    key: Option<Key>,
    section: Section,
    history: Vec<ReadingPosition>,
    form: services::ServiceForm,
    service_guard: Option<services::ServiceGuard>,
    action_edit: Option<ActionTemplate>,
    confirm: Option<Prepared>,
    local: Option<local::Review>,
    source_page: usize,
    output_page: usize,
    plain_output: bool,
    tab_choices: HashSet<(Target, u64)>,
    source_kind: Option<RecordKind>,
    selected_answers: HashSet<usize>,
    selected_sources: HashSet<Id>,
    selected_destinations: HashSet<Id>,
    result_id: Option<Id>,
    brief: Option<(Id, Handoff)>,
    publishing: Option<output::Proof>,
    task_ui: activity::TaskView,
    package_review: Option<packages::Approval>,
    index: index::View,
}

#[derive(Default)]
struct Draft {
    text: String,
    questions: VecDeque<(Id, String)>,
    papers: Vec<Paper>,
    recipients: Vec<Id>,
    explicit_recipient: bool,
    action: Option<usize>,
    pending: usize,
    read_errors: VecDeque<ReadError>,
    modified: u64,
    last_run: Option<Id>,
    recipients_locked: Vec<Connection>,
}
struct Paper {
    item: Material,
    stamp: Option<Stamp>,
    thumbnail: Option<Picture>,
}
#[derive(Clone)]
struct Picture {
    raster: Arc<gpui::RenderImage>,
    aspect: f32,
    width: u32,
    height: u32,
}
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Stamp {
    id: Id,
    version: u64,
    hash: String,
    #[serde(default)]
    history: bool,
    // Some approved materials deliberately hide their site in the model
    // request. Still match that site against a later local exclusion.
    #[serde(skip)]
    local_origin: Option<String>,
}

struct Prepared {
    id: Id,
    key: Key,
    plan: Plan,
    stamps: Vec<Stamp>,
    budget: Option<Id>,
    action_name: String,
    translation: Option<translate::Batch>,
    destination: Destination,
}
enum Plan {
    Round(RoundPreview),
    Test(Id, Box<Probe>),
}
impl Prepared {
    fn checked_sources(&self) -> bool {
        !self.stamps.is_empty() || self.previews().iter().any(|v| !v.materials().is_empty())
    }
    fn sources_changed(&self, lab: &Lab) -> bool {
        let s = self.key.scope();
        lab.paused_at >= self.id
            || matches!(&self.plan,Plan::Round(round) if round.parent().is_some_and(|id|lab.run(self.key,id).is_err()))
            || self.previews().iter().flat_map(|p| p.materials()).any(|m| {
                lab.restricted_at
                    .get(&m.target.tab)
                    .is_some_and(|&id| id >= self.id)
            })
            || lab.cancelled_barrier.get(&s).is_some_and(|&v| v >= self.id)
            || lab
                .workspace_barrier
                .get(&s.workspace)
                .is_some_and(|&v| v >= self.id)
            || (self.checked_sources() && lab.source_barrier.get(&s).is_some_and(|&v| v >= self.id))
            || (self.stamps.iter().any(|p| p.history)
                && lab.history_barrier.get(&s).is_some_and(|&v| v >= self.id))
    }
    fn previews(&self) -> &[Preview] {
        match &self.plan {
            Plan::Round(p) => p.previews(),
            Plan::Test(_, p) => std::slice::from_ref(p.preview()),
        }
    }
    fn release(self, c: &mut Core) {
        c.lab.provisional.remove(&(self.key, self.id));
        if let Some(id) = self.budget {
            c.research.stop_budget(id)
        }
    }
}

struct Run {
    key: Key,
    // A late export must find this exact retained task after storage has
    // checked all versions and origin permissions a final time.
    retained: Arc<()>,
    text_checks: Vec<std::sync::OnceLock<Option<output::TextCheck>>>,
    study: Study,
    started: u64,
    title: String,
    stamps: Vec<Stamp>,
    origins: HashSet<String>,
    // A follow-up may quote an earlier answer without including its pages
    // again. Keep provenance even if an old saved round is later evicted.
    source_tabs: HashSet<Id>,
    saved: Option<Id>,
    finished: bool,
    verdicts: HashMap<(usize, usize), zhi_intelligence::Verdict>,
    images: HashMap<Id, Picture>,
    translation: Option<translate::Batch>,
    translation_applied: bool,
    destination: Destination,
}
#[derive(Clone, Copy)]
struct Grab {
    key: Key,
    source: Target,
    mode: ReadMode,
    route: u64,
    started: Instant,
}
struct ReadError {
    grab: Grab,
    message: String,
}
struct TestRun {
    provider: Id,
    tabs: HashSet<Id>,
    origins: HashSet<String>,
    pending: PendingProbe,
    started: Instant,
    target: Target,
}
struct Discovery {
    provider: Id,
    target: Target,
    started: Instant,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct StudySave {
    study: Id,
    column: Option<usize>,
}
impl StudySave {
    fn archive(save: Option<Self>) -> Option<Id> {
        save.and_then(|v| v.column.is_none().then_some(v.study))
    }
}
enum Persistence {
    Check(Box<Prepared>),
    Save(Key, Option<StudySave>),
    Publish(Key, Id, Publication),
    Records(Key),
    Acquire(Key, Stamp, memory::Acquire),
}
struct Publication {
    _permission: Arc<()>,
}
enum Mail {
    Profile(services::ProfileResult),
    Image(Key, Id, Fallible<Paper>),
    File(Key, Id, Fallible<Paper>),
    Weekly(Scope, Id, Fallible<(String, Vec<Stamp>)>),
    RuleReady,
}
struct Inbox {
    tx: mpsc::Sender<Mail>,
    rx: mpsc::Receiver<Mail>,
}
impl Default for Inbox {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self { tx, rx }
    }
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Config {
    personal: Option<Id>,
    per_action: HashMap<usize, Id>,
    scoped_action: HashMap<String, Id>,
    actions: Vec<ActionTemplate>,
    work: activity::Preferences,
    sites: Vec<translate::Site>,
    websites: Vec<services::Website>,
    memory: Vec<(Scope, Stamp)>,
}
#[derive(Default)]
pub struct Lab {
    plan_enabled: bool,
    loaded: bool,
    paused_at: Id,
    config: Config,
    drafts: HashMap<Key, Draft>,
    profiles: HashMap<Id, services::ServiceState>,
    login: HashMap<Id, services::AccountJob>,
    captures: HashMap<Id, Grab>,
    queued: VecDeque<(Id, Grab)>,
    provisional: HashMap<(Key, Id), Id>,
    // Key is the receiving draft. Source may be a different tab.
    images: HashMap<(Key, Id), Id>,
    files: HashSet<(Key, Id)>,
    history: VecDeque<Run>,
    tests: HashMap<Id, TestRun>,
    discovery: HashMap<Id, Discovery>,
    storage: HashMap<Id, Persistence>,
    inbox: Inbox,
    routes: HashMap<Id, u64>,
    messages: HashMap<Key, (String, Tone)>,
    saved: HashMap<Scope, Vec<Record>>,
    source_barrier: HashMap<Scope, Id>,
    restricted_at: HashMap<Id, Id>,
    history_barrier: HashMap<Scope, Id>,
    cancelled_barrier: HashMap<Scope, Id>,
    workspace_barrier: HashMap<Id, Id>,
    activity: activity::Activity,
    translation: translate::State,
    packages: packages::State,
    indexes: HashMap<Id, index::Session>,
    last_remote: HashMap<Scope, (Id, String)>,
    last_housekeeping: Option<Instant>,
}
impl Lab {
    fn draft(&mut self, key: Key) -> &mut Draft {
        let item = self.drafts.entry(key).or_default();
        item.modified = now();
        item
    }
    fn run(&self, k: Key, id: Id) -> Fallible<&Run> {
        self.history
            .iter()
            .find(|r| r.study.id() == id && r.key.scope() == k.scope())
            .ok_or_else(|| "该项目没有可恢复的任务".into())
    }
    fn msg(&mut self, key: Key, text: impl Into<String>, tone: Tone) {
        self.messages.insert(key, (text.into(), tone));
    }
}

impl Core {
    /// A recycled workspace may share an environment with a live project.
    /// Drop only this project's transient state, keeping independent local
    /// records and the interruption ledger available for explicit recovery.
    pub fn lab_revoke_workspace(&mut self, workspace: Id) {
        self.lab_init();
        self.lab
            .indexes
            .retain(|_, s| s.key.scope().workspace != workspace);
        let cutoff = self.ticket();
        self.lab.workspace_barrier.insert(workspace, cutoff);
        self.research.revoke_workspace(workspace);
        self.lab_cancel_workspace_accounts(workspace);
        self.lab.packages.workspace_removed(workspace);
        self.lab.translation.workspace_removed(workspace);
        self.lab_pause_workspace(workspace);
        let mut budgets = HashSet::new();
        self.lab.history.retain(|r| {
            if r.key.target.workspace == workspace {
                budgets.insert(r.study.budget());
                false
            } else {
                true
            }
        });
        self.lab.provisional.retain(|(key, _), id| {
            if key.target.workspace == workspace {
                budgets.insert(*id);
                false
            } else {
                true
            }
        });
        self.lab.storage.retain(|_, v| match v {
            Persistence::Check(p) if p.key.target.workspace == workspace => {
                budgets.extend(p.budget);
                false
            }
            Persistence::Records(k)
            | Persistence::Acquire(k, ..)
            | Persistence::Save(k, _)
            | Persistence::Publish(k, ..) => k.target.workspace != workspace,
            _ => true,
        });
        for id in budgets {
            self.research.stop_budget(id);
        }
        self.lab
            .discovery
            .retain(|_, v| v.target.workspace != workspace);
        self.lab
            .tests
            .retain(|_, v| v.target.workspace != workspace);
        self.lab
            .captures
            .retain(|_, v| v.key.target.workspace != workspace);
        self.lab
            .queued
            .retain(|(_, v)| v.key.target.workspace != workspace);
        self.lab
            .images
            .retain(|(k, _), _| k.target.workspace != workspace);
        self.lab
            .files
            .retain(|(k, _)| k.target.workspace != workspace);
        self.lab
            .drafts
            .retain(|k, _| k.target.workspace != workspace);
        self.lab
            .messages
            .retain(|k, _| k.target.workspace != workspace);
        self.lab.saved.retain(|s, _| s.workspace != workspace);
        self.lab.last_remote.retain(|s, _| s.workspace != workspace);
        for state in self.lab.profiles.values_mut() {
            if state
                .catalog_owner
                .is_some_and(|(s, _)| s.workspace == workspace)
            {
                state.models.clear();
                state.catalog_owner = None;
                state.catalog_epoch = 0;
                state.refreshed = 0;
            }
        }
        self.repaint();
    }
    pub fn lab_forget_many(&mut self, s: Scope, ids: &HashSet<Id>) {
        if ids.is_empty() {
            return;
        }
        self.lab
            .indexes
            .retain(|_, v| v.key.scope() != s || !v.pins.iter().any(|p| ids.contains(&p.id)));
        for &id in ids {
            self.research.forget_source(id);
        }
        let n = self.lab.config.memory.len();
        self.lab
            .config
            .memory
            .retain(|(scope, pin)| *scope != s || !ids.contains(&pin.id));
        if n != self.lab.config.memory.len() {
            let _ = self.lab_persist();
        }
        self.lab_invalidate(s, ids);
    }
    pub fn lab_detach(&mut self, window: Id) {
        self.lab.indexes.remove(&window);
        // The application owns submitted studies. A closed window can no
        // longer confirm a selection, review a pending source or edit images.
        self.lab.drafts.retain(|k, _| k.window != window);
        self.lab.messages.retain(|k, _| k.window != window);
        self.lab.images.retain(|(k, _), _| k.window != window);
        self.lab.files.retain(|(k, _)| k.window != window);
        self.lab.captures.retain(|_, v| v.key.window != window);
        self.lab.queued.retain(|(_, v)| v.key.window != window);
        self.lab.translation.detach(window);
        let mut budgets = Vec::new();
        self.lab.provisional.retain(|(k, _), budget| {
            if k.window == window {
                budgets.push(*budget);
                false
            } else {
                true
            }
        });
        self.lab.storage.retain(|_, state| match state {
            Persistence::Check(p) if p.key.window == window => {
                budgets.extend(p.budget);
                false
            }
            Persistence::Records(k)
            | Persistence::Acquire(k, ..)
            | Persistence::Save(k, _)
            | Persistence::Publish(k, ..) => k.window != window,
            _ => true,
        });
        for budget in budgets {
            self.research.stop_budget(budget);
        }
    }
    /// This runs on the storage callback path, before any window receives
    /// its own response. A closed panel cannot keep a source dispatchable.
    pub fn lab_forget_record(&mut self, s: Scope, id: Id) {
        self.lab_forget_many(s, &HashSet::from([id]));
    }
    pub fn lab_recheck_scope(&mut self, s: Scope) {
        // Clear History removes Kind::History only. A watch baseline, note,
        // bookmark or an unrelated page must not be paused or discarded.
        let barrier = self.ticket();
        self.lab.history_barrier.insert(s, barrier);
        let mut revoked = HashSet::new();
        for (k, d) in &mut self.lab.drafts {
            if k.scope() != s {
                continue;
            }
            d.papers.retain(|p| {
                if let Some(stamp) = &p.stamp
                    && stamp.history
                {
                    revoked.insert(stamp.id);
                    return false;
                }
                true
            });
        }
        let mut budgets = HashSet::new();
        for r in self.lab.history.iter().filter(|r| r.key.scope() == s) {
            for p in r.stamps.iter().filter(|p| p.history) {
                budgets.insert(r.study.budget());
                revoked.insert(p.id);
            }
        }
        self.lab
            .history
            .retain(|r| !budgets.contains(&r.study.budget()));
        for id in budgets {
            self.research.stop_budget(id);
        }
        for id in revoked {
            self.research.revoke_source(id);
        }
        let stale = self
            .lab
            .storage
            .iter()
            .filter_map(|(&id, v)| match v {
                Persistence::Check(p)
                    if p.key.scope() == s && p.stamps.iter().any(|p| p.history) =>
                {
                    Some(id)
                }
                Persistence::Acquire(k, p, _) if k.scope() == s && p.history => Some(id),
                _ => None,
            })
            .collect::<Vec<_>>();
        for id in stale {
            let k = match self.lab.storage.remove(&id) {
                Some(Persistence::Check(p)) => {
                    let k = p.key;
                    p.release(self);
                    k
                }
                Some(Persistence::Acquire(k, ..)) => k,
                _ => continue,
            };
            self.lab
                .msg(k, "历史已清理，原来的访问记录没有加入或发送", Tone::Warn);
        }
        self.repaint();
    }
    fn lab_invalidate(&mut self, s: Scope, ids: &HashSet<Id>) {
        self.agent_sources_changed(s);
        let barrier = self.ticket();
        self.lab.source_barrier.insert(s, barrier);
        let affected = |source: Id| ids.contains(&source);
        if let Some(rows) = self.lab.saved.get_mut(&s) {
            rows.retain(|v| !affected(v.id));
        }
        let mut revoked = HashSet::new();
        for (k, draft) in &mut self.lab.drafts {
            if k.scope() != s {
                continue;
            }
            draft.papers.retain(|p| {
                if let Some(stamp) = &p.stamp
                    && affected(stamp.id)
                {
                    revoked.insert(stamp.id);
                    return false;
                }
                true
            });
        }
        let mut budgets = HashSet::new();
        for r in &self.lab.history {
            if r.key.scope() != s {
                continue;
            }
            let mut drop = r.saved.is_some_and(affected);
            for stamp in &r.stamps {
                if affected(stamp.id) {
                    revoked.insert(stamp.id);
                    drop = true;
                }
            }
            if drop {
                budgets.insert(r.study.budget());
            }
        }
        self.lab
            .history
            .retain(|r| !budgets.contains(&r.study.budget()));
        for budget in budgets {
            self.research.stop_budget(budget);
        }
        for source in revoked {
            self.research.revoke_source(source);
        }
        let old = self
            .lab
            .storage
            .iter()
            .filter_map(|(op, v)| match v {
                Persistence::Check(p) if p.key.scope() == s && p.checked_sources() => Some(*op),
                Persistence::Records(k) if k.scope() == s => Some(*op),
                Persistence::Acquire(k, pin, _) if k.scope() == s && affected(pin.id) => Some(*op),
                _ => None,
            })
            .collect::<Vec<_>>();
        for op in old {
            if let Some(Persistence::Check(p)) = self.lab.storage.remove(&op) {
                self.lab
                    .msg(p.key, "资料已发生变更，本次未发送", Tone::Warn);
                p.release(self);
            }
        }
        self.lab_forget_watch(s, ids);
        self.lab_invalidate_flow(s);
        self.repaint();
    }
    fn lab_init(&mut self) {
        if self.lab.loaded {
            return;
        }
        self.lab.loaded = true;
        let cfg = std::mem::take(&mut self.b.lab_config);
        match serde_json::from_value::<Config>(cfg.clone()) {
            Ok(v) => self.lab.config = v,
            Err(_) if cfg.is_null() => {}
            Err(_) => {
                self.error(1, "研究设置无法读取，保留原设置并暂停保存");
                self.lab.activity.config_locked = true;
            }
        }
        self.b.lab_config = cfg;
        if self.lab.config.actions.is_empty() {
            self.lab.config.actions = ActionTemplate::presets();
        }
        self.lab.routes = self
            .b
            .environments
            .iter()
            .map(|e| (e.id, e.revision))
            .collect();
        self.lab_load_profiles();
        self.lab_init_activity();
    }
    fn lab_persist(&mut self) -> Fallible {
        if self.lab.activity.config_locked {
            return Err("原设置无法读取，暂不能覆盖".into());
        }
        self.b.lab_config =
            serde_json::to_value(&self.lab.config).map_err(|_| "研究设置无法编码")?;
        self.changed();
        Ok(())
    }
    fn lab_provider(&self, id: Id) -> Fallible<&Connection> {
        self.b
            .providers
            .iter()
            .find(|p| p.config.id == id)
            .map(|p| &p.config)
            .ok_or_else(|| "连接已移除，请重新选择".into())
    }
    fn lab_route(&self, t: Target, c: &Connection) -> Fallible<Route> {
        if self.b.scope_private(scope(t)) {
            return Err("临时或无痕资料不参与普通研究".into());
        }
        let env = self.b.env(t.environment).ok_or("原环境已结束")?;
        if c.local_only && c.is_local() {
            return Ok(Route::Direct);
        }
        if c.is_local() && !env.proxy.is_empty() {
            return Err(
                "此环境启用了代理。本机服务需单独开启“限本机处理”，避免把回环地址转给代理".into(),
            );
        }
        if !env.ready() {
            return Err("此环境尚未确认线路，已暂停发送".into());
        }
        if env.proxy.is_empty() {
            Ok(Route::Direct)
        } else {
            Ok(Route::Proxy(env.proxy.clone()))
        }
    }
    pub fn lab_waiting(&self, id: u64) -> bool {
        self.lab.storage.contains_key(&id)
    }
    pub fn lab_poll(&mut self) {
        self.lab_init();
        if self.life.interactive() {
            self.lab_pump_reads();
        }
        self.lab_poll_packages();
        self.lab_poll_indexes();
        for _ in 0..32 {
            let Ok(msg) = self.lab.inbox.rx.try_recv() else {
                break;
            };
            match msg {
                Mail::Profile(result) => self.lab_profile_result(result),
                Mail::Weekly(s, id, result) => self.lab_weekly_done(s, id, result),
                Mail::RuleReady => {}
                Mail::Image(k, id, r) => {
                    if self.lab.images.remove(&(k, id)).is_some() {
                        self.lab_receive_image(k, id, r)
                    }
                }
                Mail::File(k, id, r) => {
                    if self.lab.files.remove(&(k, id)) && self.lab.drafts.contains_key(&k) {
                        self.lab_finish_grab(k, r);
                    }
                }
            }
            self.repaint();
        }
        // One fresh snapshot per task, even if the originating panel is hidden.
        for _ in 0..8 {
            let Some(e) = self.research.poll() else { break };
            self.lab_remote(&e);
            if !self.lab_provider_event(&e) {
                self.lab_study_event(e)
            }
            self.repaint();
        }
        if self
            .lab
            .last_housekeeping
            .is_none_or(|s| s.elapsed() >= Duration::from_millis(250))
        {
            self.lab.last_housekeeping = Some(Instant::now());
            self.lab_housekeeping();
            self.lab_tick_activity();
        }
    }
    fn lab_housekeeping(&mut self) {
        let mut changed = Vec::new();
        for e in &self.b.environments {
            if self
                .lab
                .routes
                .insert(e.id, e.revision)
                .is_some_and(|prev| prev != e.revision)
            {
                changed.push(e.id);
            }
        }
        for env in changed {
            self.lab_revoke_environment(env);
        }
        let expired = self
            .lab
            .routes
            .keys()
            .filter(|id| self.b.env(**id).is_none())
            .copied()
            .collect::<Vec<_>>();
        for id in expired {
            self.lab_revoke_environment(id);
            self.lab.routes.remove(&id);
        }
        self.lab
            .drafts
            .retain(|k, _| !self.b.scope_private(k.scope()));
        self.lab.saved.retain(|s, _| !self.b.scope_private(*s));
        self.lab
            .last_remote
            .retain(|s, _| !self.b.scope_private(*s));
        self.lab.packages.retain(|s| !self.b.scope_private(s));
        self.lab
            .messages
            .retain(|k, _| !self.b.scope_private(k.scope()));
        self.lab
            .history
            .retain(|r| !self.b.scope_private(r.key.scope()));
        let old = self
            .lab
            .captures
            .iter()
            .filter(|(_, g)| g.started.elapsed() > Duration::from_secs(35))
            .map(|(i, _)| *i)
            .collect::<Vec<_>>();
        for id in old {
            if let Some(g) = self.lab.captures.remove(&id) {
                self.lab_read_error(g, "页面采集超时，原有资料已保留".into());
            }
        }
        self.lab_check_accounts();
        self.lab_translation_poll();
    }
    /// Revoke work that could cause a new outbound request or page action.
    /// Previously committed local writes still need their normal receipts.
    /// No preview, timer callback or approved account operation is replayed.
    pub fn lab_pause_all(&mut self) {
        self.lab.indexes.clear();
        self.lab.paused_at = self.ticket();
        self.research.pause_all();
        self.lab.provisional.clear();
        self.lab.packages.pause();
        self.lab_pause_accounts();
        self.lab_pause_activity();
        self.lab.translation.pause();
        self.lab.captures.clear();
        self.lab.queued.clear();
        self.lab.files.clear();
        self.lab
            .storage
            .retain(|_, v| matches!(v, Persistence::Save(..) | Persistence::Records(_)));
        // Preserve a local edit that is burning a cover into existing pixels,
        // but never accept a later screenshot or file into the draft.
        let drafts = &self.lab.drafts;
        self.lab.images.retain(|(k, id), _| {
            drafts
                .get(k)
                .is_some_and(|d| d.papers.iter().any(|p| p.item.id == *id))
        });
        let mut affected = Vec::new();
        for (k, d) in &mut self.lab.drafts {
            if d.pending != 0 {
                d.pending = self.lab.images.keys().filter(|(key, _)| key == k).count();
                affected.push(*k);
            }
        }
        for k in affected {
            self.lab.msg(
                k,
                "资料采集已停止，原草稿保留。请重新核对所选内容",
                Tone::Warn,
            );
        }
        self.repaint();
    }
    pub fn lab_stop(&mut self) {
        self.lab.indexes.clear();
        self.lab.packages.stop();
        self.research.stop();
        for (_, j) in self.lab.login.drain() {
            j.handle.abort();
        }
        self.lab.captures.clear();
        self.lab.queued.clear();
        self.lab.images.clear();
        self.lab.files.clear();
        self.lab.storage.clear();
        self.lab.provisional.clear();
        self.lab.profiles.clear();
        self.lab.translation = translate::State::default();
        self.lab_stop_activity();
    }
    pub fn lab_result(&mut self, key: u64, target: Target, result: Fallible<serde_json::Value>) {
        if !self.life.interactive() {
            return;
        }
        if let Some(g) = self.lab.captures.remove(&key) {
            self.lab_complete_capture(g, target, result);
            self.lab_pump_reads();
        } else if self.lab.translation.waiting(key) {
            self.lab_translation_reply(key, target, result);
        } else {
            self.lab_activity_result(key, target, result);
        }
    }
}

impl Shell {
    fn lab_scroll(&mut self) -> Option<&mut Layer> {
        if let Some(layer) = self.stack.last_mut() {
            Some(layer)
        } else {
            self.dock.as_mut().map(|(_, layer)| layer)
        }
    }
    fn lab_go(&mut self, section: Section) {
        let old = self.lab_ui.section;
        // Swapping or choosing a column changes the comparison in place.
        // The renderer clamps the page when a shorter answer is selected.
        if let (Section::Parallel(a, source, ..), Section::Parallel(b, other, ..)) = (old, section)
            && a == b
            && source == other
        {
            self.lab_ui.section = section;
            self.ui_dirty = true;
            self.keyboard = None;
            return;
        }
        if old != section {
            let scroll = self.visible_layer().map_or(0., |l| l.scroll);
            self.lab_ui.history.push(ReadingPosition {
                section: old,
                scroll,
                source_page: self.lab_ui.source_page,
                output_page: self.lab_ui.output_page,
            });
            if self.lab_ui.history.len() > 20 {
                self.lab_ui.history.remove(0);
            }
        }
        self.lab_ui.section = section;
        self.lab_ui.source_page = 0;
        self.lab_ui.output_page = 0;
        if let Some(l) = self.lab_scroll() {
            l.scroll = 0.;
        }
        self.ui_dirty = true;
        self.keyboard = None;
    }
    fn lab_reset(&mut self, section: Section) {
        self.lab_go(section);
        self.lab_ui.history.clear();
    }
    pub fn lab_back(&mut self, c: &mut Core, w: &mut Window, cx: &mut Cx) -> bool {
        let Some(position) = self.lab_ui.history.pop() else {
            return false;
        };
        if self.lab_ui.section == Section::Review
            && let Some(p) = self.lab_ui.confirm.take()
        {
            p.release(c)
        }
        if self.lab_ui.section == Section::EditService {
            self.set(Field::Secret, "", w, cx)
        }
        self.lab_restore_position(position);
        self.for_shell(w, cx);
        self.keyboard = None;
        self.ui_dirty = true;
        cx.notify();
        true
    }
    fn lab_restore_position(&mut self, position: ReadingPosition) {
        self.lab_ui.section = position.section;
        self.lab_ui.source_page = position.source_page;
        self.lab_ui.output_page = position.output_page;
        if let Some(l) = self.lab_scroll() {
            l.scroll = position.scroll;
        }
    }
    pub fn lab_open(&mut self, c: &mut Core, l: &Layer, w: &mut Window, cx: &mut Cx) -> Fallible {
        c.lab_init();
        let key = Key::new(self.id, l);
        if let Some(old) = self.lab_ui.confirm.take() {
            old.release(c)
        }
        if self.lab_ui.key != Some(key) {
            if let Some(old) = self.lab_ui.key
                && !c.b.scope_private(old.scope())
            {
                c.lab.draft(old).text = self.text(Field::Question, cx);
            }
            self.lab_ui = LabWindow {
                key: Some(key),
                ..LabWindow::default()
            };
            let text = if c.b.scope_private(key.scope()) {
                String::new()
            } else {
                c.lab.draft(key).text.clone()
            };
            self.set(Field::Question, text, w, cx);
            self.set(Field::Secret, "", w, cx);
            self.set(Field::Lab(15), "6", w, cx);
            self.set(Field::Lab(16), "", w, cx);
            self.set(Field::Lab(12), "", w, cx);
            for f in [6, 7, 13, 17, 18, 19, 25, 26, 27, 40, 41] {
                self.set(Field::Lab(f), "", w, cx);
            }
        }
        let section = match l.what.tool() {
            Some(Tool::Tasks) => Section::Tasks,
            Some(Tool::Rules) => Section::Rules,
            Some(Tool::Translate) => Section::Translate,
            _ => Section::Home,
        };
        self.lab_reset(section);
        if !c.b.scope_private(key.scope()) {
            self.lab_choose_default(c, key);
            self.lab_read_saved(c, key)?;
            if section == Section::Translate {
                self.lab_open_translation(c, key, w, cx);
            }
        }
        Ok(())
    }

    pub fn lab_panel(&self, c: &Core, l: &Layer, m: &mut Panel, cx: &Cx, _t: Tool) {
        let k = Key::new(self.id, l);
        if self.lab_ui.key != Some(k) {
            m.status(
                "另一面板正在使用研究工具。可先保留草稿，再回到这项工作",
                Tone::Warn,
            );
            m.key("回到此面板", cmd(A::Reopen));
            return;
        }
        let section = self.lab_ui.section;
        if c.b.space(k.target.workspace).is_none() {
            m.status("原工作区已关闭", Tone::Warn);
            return;
        }
        let Some(env) = c.b.env(k.target.environment) else {
            m.status("原环境已关闭", Tone::Warn);
            return;
        };
        if env.private {
            m.explain(
                "此窗口使用临时身份。研究、个人规则和交接已暂停，关闭后不保留资料。",
                Tone::Warn,
            );
            m.tool(Tool::Read);
            return;
        }
        let child = l.presentation == crate::portals::Presentation::Child;
        let project = c.b.project_label(k.target.workspace);
        m.badge = if child {
            format!("工作区  {}", project_badge(&project, k.target.workspace, 7))
        } else {
            project_badge(&project, k.target.workspace, 9)
        };
        if self.lab_ui.key == Some(k) && !self.lab_ui.history.is_empty() {
            m.key("‹  返回", cmd(A::Back))
        }
        // The independent window already names the launch identity.
        // Keep the project, route and document visible without repeating
        // that identity or silently moving the draft to a new tab.
        let route = if child {
            format!("线路  {}", short(env.label(), 14))
        } else {
            format!(
                "{}  ·  {}",
                project_badge(&c.b.identity_label(env.id), env.id, 12),
                short(env.label(), 10)
            )
        };
        if let Ok(tab) = c.b.resolve(k.target) {
            m.label(format!("{route}  ·  {}", short(tab.display(), 18)));
        } else {
            m.explain(
                format!("{route}  ·  原页已变化。使用网页前请重新选择"),
                Tone::Warn,
            );
        }
        if let Some((s, tone)) = c.lab.messages.get(&k) {
            m.explain(short(s, 220), *tone)
        }
        if let Some((id, text)) = c.lab.drafts.get(&k).and_then(|d| d.questions.front()) {
            m.label("搜索带来的问题尚未并入草稿");
            m.paragraph(short(text, 110));
            if section == Section::Home {
                m.keys([
                    ("加入问题", cmd(A::Question(*id, true)), false),
                    ("丢弃这条", cmd(A::Question(*id, false)), false),
                ]);
            } else {
                m.label("结束当前核对后，可回到问题接收");
            }
        }
        match section {
            Section::Recall => self.lab_index_panel(c, k, m, cx),
            Section::Packages | Section::PackageDetails(_) | Section::PackageReview(_) => {
                self.lab_package_panel(c, k, section, m)
            }
            Section::Services
            | Section::EditService
            | Section::Service(_)
            | Section::Subscription
            | Section::Websites
            | Section::WebsiteSetup(_)
            | Section::ForgetKey(_)
            | Section::ConfirmRemove(_)
            | Section::ConfirmLogout(_) => self.lab_services(c, k, section, m, cx),
            Section::Packet | Section::Delta => self.lab_local_panel(c, k, section, m),
            Section::Home
            | Section::Materials
            | Section::Templates
            | Section::QuickActions
            | Section::EditTemplate(_)
            | Section::Review
            | Section::Source(_) => self.lab_compose(c, k, section, m, child),
            Section::Answer(..)
            | Section::Compare(..)
            | Section::Parallel(..)
            | Section::Citations(..)
            | Section::Generated(..)
            | Section::Evidence(..)
            | Section::Original(..)
            | Section::Brief(_)
            | Section::Publish(_)
            | Section::Saved(_) => self.lab_output(c, k, section, m, cx),
            Section::Tasks
            | Section::Rules
            | Section::Workflows
            | Section::ChainEdit
            | Section::ChainTrial
            | Section::ChainStatus(_)
            | Section::FlowReport(_)
            | Section::RuleEdit
            | Section::RuleTrial
            | Section::RuleImport
            | Section::RuleHits
            | Section::RuleReading => self.lab_activity(c, k, section, m, cx),
            Section::Watches
            | Section::WatchNew
            | Section::WatchPreview
            | Section::WatchDetail(_)
            | Section::WatchText(..) => self.lab_activity(c, k, section, m, cx),
            Section::Translate => self.lab_translate(c, k, m, cx),
            Section::RawTranslation(id) => {
                if let Ok(r) = c.lab.run(k, id)
                    && r.translation.is_some()
                    && let Some(col) = r.study.columns().first()
                {
                    compose::pages(m, col.text(), self.lab_ui.output_page, |n| {
                        cmd(A::Result(output::OutputAction::Page(n)))
                    });
                } else {
                    m.status("原任务已关闭", Tone::Warn);
                }
            }
        }
        if child {
            // The launch tool is in the native title bar. Use the inner
            // header for the current step, including keyboard navigation.
            m.title = match section {
                Section::Home
                    if c.b.look(k.target.workspace).style == crate::prefs::Style::Elegant =>
                {
                    "研究问题"
                }
                Section::Home => "研究草稿",
                Section::Materials => "选择资料",
                Section::Source(_) => "核对原文与截图",
                Section::Review => "发送前核对",
                Section::Templates => "研究动作",
                Section::QuickActions => "快捷动作",
                Section::EditTemplate(_) => "编辑研究动作",
                Section::Answer(..) => "回答与来源",
                Section::Generated(..) => "成果草稿",
                Section::Original(..) => "原始资料",
                Section::Brief(_) => "交接简报",
                Section::Publish(_) => "另存研究成果",
                Section::Saved(_) => "任务存档",
                Section::Tasks => "进度与存档",
                Section::Rules => "规则与优先级",
                Section::RuleTrial => "只读试算",
                Section::RuleHits => "最近命中",
                Section::RuleEdit => "编辑规则",
                Section::RuleImport => "导入预览",
                Section::RuleReading => "阅读正文",
                Section::Translate => "选段与网页正文",
                Section::RawTranslation(_) => "原始译文",
                _ => return,
            }
            .into();
        }
    }

    pub fn lab_action(
        &mut self,
        c: &mut Core,
        a: LabAction,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        if !c.life.interactive() {
            return Err("当前已暂停，请恢复后重新核对".into());
        }
        c.lab_init();
        if let A::Quick(target, selection) = &a {
            return self.lab_quick(c, *target, *selection, w, cx);
        }
        if let A::Agent(choice) = &a {
            return self.agent_choice(c, *choice, w, cx);
        }
        let l = self.visible_layer().ok_or("原面板已关闭")?;
        if !matches!(
            l.what,
            Sheet::Tool(Tool::Ai | Tool::Rules | Tool::Tasks | Tool::Translate)
        ) {
            return Err("当前不在研究或任务面板".into());
        }
        let key = Key::new(self.id, l);
        if a == A::Reopen {
            let layer = l.clone();
            return self.lab_open(c, &layer, w, cx);
        }
        let translating = l.what.tool() == Some(Tool::Translate);
        if self.lab_ui.key != Some(key) || c.b.scope_private(key.scope()) {
            return Err("来源已变化，请回到原面板".into());
        }
        c.lab.messages.remove(&key);
        match a {
            A::Quick(..) | A::Agent(_) | A::Reopen => return Err("快捷动作已失效".into()),
            A::Question(id, accept) => {
                if self.lab_ui.section != Section::Home || self.lab_ui.confirm.is_some() {
                    return Err("请在问题草稿中核对".into());
                }
                let text = c
                    .lab
                    .draft(key)
                    .questions
                    .front()
                    .filter(|(n, _)| *n == id)
                    .map(|(_, s)| s.clone())
                    .ok_or("原问题已变化")?;
                if accept {
                    self.lab_write_question(c, key, &text, w, cx)?;
                }
                c.lab.draft(key).questions.pop_front();
            }
            A::Overview => self.lab_reset(if translating {
                Section::Translate
            } else {
                Section::Home
            }),
            A::Package(op) => self.lab_package_action(c, key, op)?,
            A::Index(op) => self.lab_index_action(c, key, op, w, cx)?,
            A::Go(to) => {
                if let Section::ConfirmLogout(id)
                | Section::ConfirmRemove(id)
                | Section::ForgetKey(id) = to
                {
                    self.lab_ui.service_guard = Some(services::ServiceGuard::read(c, id)?);
                }
                self.lab_go(to);
            }
            A::Back => {
                self.lab_back(c, w, cx);
            }
            A::Clear | A::NewChat | A::Compose => self.lab_compose_action(c, key, a, w, cx)?,
            A::Provider(p) => self.lab_service_action(c, key, p, w, cx)?,
            A::Draft(action) => self.lab_draft_action(c, key, action, w, cx)?,
            A::Local(action) => self.lab_local_action(c, key, action)?,
            A::Result(action) => self.lab_result_action(c, key, action, w, cx)?,
            A::Activity(action) => self.lab_activity_action(c, key, action, w, cx)?,
            A::Translate(action) => self.lab_translate_action(c, key, action, w, cx)?,
            A::Confirm(id) => self.lab_submit(c, key, id, w, cx)?,
            A::CancelPreview => {
                let translated = self
                    .lab_ui
                    .confirm
                    .as_ref()
                    .is_some_and(|p| p.translation.is_some());
                if let Some(p) = self.lab_ui.confirm.take() {
                    p.release(c)
                }
                self.lab_reset(if translated {
                    Section::Translate
                } else {
                    Section::Home
                })
            }
            A::Cancel(id) => self.lab_cancel(c, key, id)?,
            A::CancelRead(id) => c.lab_cancel_read(key.scope(), id)?,
            A::StopAll => self.lab_stop_project(c, key),
        }
        self.ui_dirty = true;
        c.repaint();
        cx.notify();
        Ok(())
    }
}
