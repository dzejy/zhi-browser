//! Browser-backed monitoring. Every read is bound to an existing project,
//! environment, tab, exact public address and confirmed route. Scheduled
//! samples are read-only. Accepting a new baseline is a separate user action.
use super::*;
use std::sync::mpsc::{self, Receiver, Sender};
use zhi_engine::Action;
use zhi_intelligence::work::{Diff, Digest, Page, Region, Risk, Schedule, Trigger, ordinary_url};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Watch {
    id: Id,
    scope: Scope,
    tab: Id,
    name: String,
    url: String,
    route: String,
    region: Region,
    schedule: Schedule,
    digest: Digest,
    source: Id,
    version: u64,
    hash: String,
    success: u64,
    #[serde(default)]
    blocked: bool,
    #[serde(default)]
    pending_result: bool,
}
impl Watch {
    fn valid(&self) -> bool {
        self.id != 0
            && self.tab != 0
            && self.scope.workspace != 0
            && self.scope.environment != 0
            && ordinary_url(&self.url).is_ok()
            && self.region.validate().is_ok()
            && self.schedule.validate().is_ok()
            && !self.name.is_empty()
            && self.name.chars().count() <= 64
            && !self.name.contains(char::is_control)
            && self.digest.from_hour < 24
            && self.digest.until_hour < 24
            && (self.source == 0 && self.version == 0 && self.hash.is_empty()
                || self.source != 0 && self.version != 0 && self.hash.len() == 64)
    }
}
#[derive(Default)]
pub(super) struct Form {
    preview: Option<Watch>,
    skip_time: bool,
    page: usize,
    change_ticket: Id,
    selected: HashSet<usize>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Edit {
    Open,
    New(u64),
    SkipTime,
    Preview,
    Start,
    Check(Id),
    Reload(Id),
    Pause(Id),
    Resume(Id),
    Cancel(Id),
    Unfollow(Id),
    Baseline(Id),
    Accept(Id),
    Reject(Id),
    Choose(Id, Id),
    Select(Id, Id, usize),
    Attach(Id, Id, bool),
    SaveDelta(Id),
    Bind(Id),
    Page(usize),
}
use Edit as E;
fn watch(e: E) -> Intent {
    action(L::Watch(e))
}
struct Proposal {
    ticket: Id,
    before: Record,
    after: String,
    diff: Diff,
}
impl Proposal {
    fn row(&self, index: usize) -> Option<(bool, &(usize, String))> {
        if let Some(row) = self.diff.removed.get(index) {
            return Some((false, row));
        }
        self.diff
            .added
            .get(index - self.diff.removed.len())
            .map(|v| (true, v))
    }
    fn selected_markdown(&self, form: &Form) -> Fallible<String> {
        if form.change_ticket != self.ticket || form.selected.is_empty() {
            return Err("请先选择本次要核对的变化".into());
        }
        let mut selection = Diff::default();
        let mut indexes = form.selected.iter().copied().collect::<Vec<_>>();
        indexes.sort_unstable();
        for index in indexes {
            let (added, line) = self.row(index).ok_or("选中的变化已过期")?;
            if added {
                selection.added.push(line.clone())
            } else {
                selection.removed.push(line.clone())
            }
        }
        Ok(selection.markdown())
    }
}
enum Step {
    Authorizing { refresh: bool, automatic: bool },
    Guard { automatic: bool },
    Reload { seen: Option<(Id, Instant)> },
    Capture,
    Checking,
    Saving,
    Reading,
}
struct Job {
    key: Key,
    plan: Watch,
    step: Step,
    created: Instant,
    revision: u64,
    approved: Arc<std::sync::atomic::AtomicBool>,
}
struct Mailbox {
    tx: Sender<(Id, Fallible<Event>)>,
    rx: Receiver<(Id, Fallible<Event>)>,
}
impl Default for Mailbox {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self { tx, rx }
    }
}
enum Event {
    Verified,
    Saved(Record),
    Compared(Proposal),
    Read(Record),
}
#[derive(Default)]
pub(super) struct State {
    jobs: HashMap<Id, Job>,
    results: HashMap<Id, Proposal>,
    baseline: HashMap<Id, Record>,
    messages: HashMap<Id, (Tone, String)>,
    queue: Mailbox,
    last: Option<Instant>,
}
impl State {
    pub(super) fn restrict(&mut self, tab: Id, watches: &mut [Watch]) -> bool {
        self.jobs.retain(|_, job| {
            if job.plan.tab != tab {
                return true;
            }
            job.approved
                .store(false, std::sync::atomic::Ordering::Release);
            false
        });
        let mut changed = false;
        for watch in watches.iter_mut().filter(|p| p.tab == tab) {
            changed |= watch.schedule.enabled || watch.pending_result || !watch.blocked;
            watch.schedule.enabled = false;
            watch.pending_result = false;
            watch.blocked = true;
            watch.digest.acknowledge();
            self.results.remove(&watch.id);
            self.baseline.remove(&watch.id);
            self.messages.insert(
                watch.id,
                (
                    Tone::Warn,
                    "原页面受保护，关注已暂停。请在普通网页上重新核对基准后恢复。".into(),
                ),
            );
        }
        changed
    }
    pub(super) fn pause(&mut self) {
        let mut affected = Vec::new();
        self.jobs.retain(|_, j| {
            if matches!(j.step, Step::Saving) {
                return true;
            }
            affected.push(j.plan.id);
            false
        });
        for id in affected {
            self.messages.insert(
                id,
                (
                    Tone::Warn,
                    "已暂停本次检查。上次基准保留，恢复后可手动核对".into(),
                ),
            );
        }
    }
    pub(super) fn workspace_removed(
        &mut self,
        id: Id,
        plans: &[Watch],
        paused: &mut HashSet<Scope>,
    ) {
        self.jobs.retain(|_, v| v.plan.scope.workspace != id);
        for p in plans.iter().filter(|p| p.scope.workspace == id) {
            if p.schedule.enabled {
                paused.insert(p.scope);
            }
            self.baseline.remove(&p.id);
            self.results.remove(&p.id);
            self.messages.remove(&p.id);
        }
    }
    pub(super) fn waiting(&self, id: Id) -> bool {
        self.jobs.contains_key(&id)
    }
    pub(super) fn busy(&self) -> usize {
        self.jobs.len()
    }
    pub(super) fn holds(&self, tab: Id) -> bool {
        self.jobs.values().any(|j| j.key.target.tab == tab)
    }
    fn active(&self, id: Id) -> bool {
        self.jobs.values().any(|j| j.plan.id == id)
    }
}
pub(super) fn when(stamp: u64) -> String {
    let Ok(t) = time::OffsetDateTime::from_unix_timestamp((stamp / 1000) as i64) else {
        return "时间未知".into();
    };
    let offset = time::UtcOffset::current_local_offset().unwrap_or(time::UtcOffset::UTC);
    let t = t.to_offset(offset);
    format!(
        "{}月{}日 {:02}:{:02}",
        t.month() as u8,
        t.day(),
        t.hour(),
        t.minute()
    )
}
fn digest(route: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(route))
}
fn choose(c: &Core, s: Scope, id: Id) -> Fallible<&Watch> {
    c.lab
        .config
        .work
        .watches
        .iter()
        .find(|p| p.scope == s && p.id == id)
        .ok_or_else(|| "原关注任务已移除".into())
}
fn route(c: &Core, plan: &Watch) -> Fallible<u64> {
    let env = c.b.env(plan.scope.environment).ok_or("原环境已关闭")?;
    if c.b.scope_private(plan.scope) || !env.ready() || digest(&env.proxy) != plan.route {
        return Err("身份、线路或授权已变化，未继续检查".into());
    }
    Ok(env.revision)
}
fn usable(c: &Core, t: Target, refresh: bool) -> Fallible {
    let tab = c.b.resolve(t)?;
    if c.b.private(t.tab)
        || !tab.durable()
        || tab.act.non_replayable
        || tab.act.restricted
        || tab.act.controlled
        || c.control.active(t.tab)
        || tab.act.loading
        || !tab.act.error.is_empty()
        || !tab.act.get_document
        || tab.act.status != 200
    {
        return Err("原页需为已加载、状态正常的普通 GET 文档，且没有代理控制".into());
    }
    if refresh
        && (!tab.act.activity_seen
            || tab.act.dirty
            || tab.act.playing
            || tab.act.pip
            || tab.act.streaming
            || tab.act.transferring
            || tab.act.captures != 0)
    {
        return Err("原页有输入、媒体、传输或未完成工作，已跳过刷新".into());
    }
    ordinary_url(&tab.url)?;
    Ok(())
}
fn original(c: &Core, p: &Watch) -> Fallible<Target> {
    let t = c.b.tab(p.tab).ok_or("原标签已关闭，请重新打开相同网址")?;
    if t.scope() != p.scope || t.url != p.url {
        return Err("网站或身份已改变，未读取另一个页面".into());
    }
    Ok(t.target())
}
fn record_ok(row: &Record, p: &Watch) -> bool {
    !row.private
        && !row.excluded
        && row.id == p.source
        && row.version == p.version
        && row.scope == p.scope
        && row.kind == RecordKind::Source
        && row.url == p.url
        && row.digest() == p.hash
}
fn read(db: &zhi_data::Store, p: &Watch) -> Fallible<Record> {
    check_site(db, p)?;
    let row = db
        .get(p.scope, p.source)
        .map_err(err)?
        .ok_or("原始基准已被删除")?;
    if !record_ok(&row, p) {
        return Err("原始基准版本或权限变化，需要重新核对".into());
    }
    Ok(row)
}
fn check_site(db: &zhi_data::Store, p: &Watch) -> Fallible {
    if db.site_excluded(p.scope, &p.url).map_err(err)? {
        return Err("原网站已被排除，停止本次检查并保留旧基准".into());
    }
    Ok(())
}
impl Core {
    pub(in crate::lab) fn lab_block_watches(&mut self, s: Scope, host: &str) {
        let state = &mut self.lab.activity.watch;
        state
            .jobs
            .retain(|_, j| j.plan.scope != s || !site_is(&j.plan.url, host));
        let mut changed = false;
        for watch in self
            .lab
            .config
            .work
            .watches
            .iter_mut()
            .filter(|p| p.scope == s && site_is(&p.url, host))
        {
            watch.schedule.enabled = false;
            watch.digest.acknowledge();
            watch.blocked = true;
            watch.pending_result = false;
            state.results.remove(&watch.id);
            state.baseline.remove(&watch.id);
            state.messages.insert(
                watch.id,
                (Tone::Warn, "原网站已排除，关注已暂停。现有基准保留".into()),
            );
            changed = true;
        }
        if changed {
            let _ = self.lab_persist();
        }
    }
    pub(in crate::lab) fn lab_forget_watch(&mut self, s: Scope, source: &HashSet<Id>) {
        let plans = &mut self.lab.config.work.watches;
        let mut affected = HashSet::new();
        for p in plans
            .iter_mut()
            .filter(|p| p.scope == s && source.contains(&p.source))
        {
            p.schedule.enabled = false;
            p.blocked = true;
            affected.insert(p.id);
        }
        if affected.is_empty() {
            return;
        }
        plans.retain(|p| !affected.contains(&p.id));
        let state = &mut self.lab.activity.watch;
        state.jobs.retain(|_, j| !affected.contains(&j.plan.id));
        for id in affected {
            state.baseline.remove(&id);
            state.results.remove(&id);
            state.messages.remove(&id);
        }
        let _ = self.lab_persist();
    }
    pub(super) fn lab_prepare_watches(&mut self) {
        let mut ids = HashSet::new();
        if self.lab.config.work.watches.len() > 64
            || self
                .lab
                .config
                .work
                .watches
                .iter()
                .any(|p| !p.valid() || p.source == 0 || !ids.insert(p.id))
        {
            self.lab.activity.config_locked = true;
            self.error(1, "关注任务设置或基准异常，暂停调度并保留原文件");
            return;
        }
        // Proposals are deliberately kept in memory. A pending digest alone
        // must not masquerade as a verified comparison after restart.
        let mut changed = false;
        for p in &mut self.lab.config.work.watches {
            if p.pending_result || p.digest.pending() > 0 {
                p.digest.acknowledge();
                p.pending_result = false;
                p.schedule.enabled = false;
                p.blocked = true;
                changed = true;
                self.lab.activity.watch.messages.insert(
                    p.id,
                    (
                        Tone::Warn,
                        "上次变化尚未确认，原基准已保留。请在原网页重新检查。".into(),
                    ),
                );
            }
        }
        if changed {
            let _ = self.lab_persist();
        }
    }
    fn lab_watch_new_job(&mut self, k: Key, p: Watch, step: Step, revision: u64) -> Fallible<Id> {
        if self.lab.activity.config_locked
            || self.shutting_down
            || self.b.scope_private(k.scope())
            || !p.valid()
            || k.scope() != p.scope
        {
            return Err("目标或关注设置无效".into());
        }
        let state = &self.lab.activity.watch;
        if state.jobs.len() >= 4 || state.active(p.id) || state.holds(p.tab) {
            return Err("此页已有任务或同时检查数过多".into());
        }
        if p.source == 0
            && (self.lab.config.work.watches.len()
                + state.jobs.values().filter(|j| j.plan.source == 0).count()
                >= 64
                || state.jobs.values().any(|j| {
                    j.plan.scope == p.scope && j.plan.url == p.url && j.plan.region == p.region
                }))
        {
            return Err("同一区域正在建立基准，或关注数量已达上限".into());
        }
        let id = self.ticket();
        self.lab.activity.watch.jobs.insert(
            id,
            Job {
                key: k,
                plan: p,
                step,
                created: Instant::now(),
                revision,
                approved: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            },
        );
        Ok(id)
    }
    fn lab_watch_start(&mut self, p: Watch, refresh: bool, automatic: bool) -> Fallible {
        if !self.life.interactive() || (automatic && !self.life.automatic()) {
            return Err("任务已暂停，未刷新网页".into());
        }
        let t = original(self, &p)?;
        usable(self, t, refresh)?;
        let revision = route(self, &p)?;
        if self.lab.activity.watch.results.contains_key(&p.id) {
            return Err("请先处理上一次发现的变化".into());
        }
        if refresh && self.lab_holds(t.tab) {
            return Err("原页正在处理其他任务".into());
        }
        if automatic && !self.lab_watch_background(t) {
            return Err("原页正在显示，不自动刷新当前阅读内容".into());
        }
        let k = Key {
            window: self.window_for(t.tab),
            target: t,
        };
        if p.source == 0 && (refresh || automatic) {
            return Err("建立基准只读取当前页面".into());
        }
        let first = p.source == 0;
        let step = Step::Authorizing { refresh, automatic };
        let id = self.lab_watch_new_job(k, p.clone(), step, revision)?;
        let tx = self.lab.activity.watch.queue.tx.clone();
        let dispatch = self.store.run(0, id, move |db| {
            let verified = if first {
                check_site(db, &p)
            } else {
                read(db, &p).map(|_| ())
            };
            let _ = tx.send((id, verified.map(|_| Event::Verified)));
            Ok(Update::Lab(serde_json::Value::Null))
        });
        if let Err(e) = dispatch {
            self.lab.activity.watch.jobs.remove(&id);
            return Err(e);
        }
        self.lab.msg(
            k,
            if first {
                "正在读取指定范围"
            } else {
                "正在核对原始基准与授权"
            },
            Tone::Accent,
        );
        Ok(())
    }
    fn lab_watch_background(&self, t: Target) -> bool {
        !self.site_visible(t.tab)
            && self
                .b
                .space(t.workspace)
                .is_some_and(|s| s.active != t.tab && !s.split.contains(&t.tab))
    }
    fn lab_watch_authorized(&self, j: &Job, refresh: bool, automatic: bool) -> Fallible {
        let t = j.key.target;
        if !self.life.interactive()
            || (automatic && !self.life.automatic())
            || j.created.elapsed() > Duration::from_secs(45)
            || self.shutting_down
            || self.lab.activity.config_locked
            || (j.plan.source != 0 && choose(self, j.plan.scope, j.plan.id)? != &j.plan)
            || (j.plan.source == 0 && (refresh || automatic))
            || original(self, &j.plan)? != t
            || route(self, &j.plan)? != j.revision
        {
            return Err("检查前原页面、基准或授权已变更，未刷新".into());
        }
        usable(self, t, refresh)?;
        if refresh && self.lab_holds_without_watch(t.tab) {
            return Err("原页还有其他工作，未刷新".into());
        }
        if automatic
            && (!j.plan.schedule.enabled
                || !self.lab_watch_background(t)
                || self.lab.config.work.paused.contains(&j.plan.scope))
        {
            return Err("原页正在使用或计划已暂停，本次未刷新".into());
        }
        Ok(())
    }
    fn lab_watch_verified(&mut self, id: Id) -> Fallible {
        let Some(job) = self.lab.activity.watch.jobs.get(&id) else {
            return Ok(());
        };
        let Step::Authorizing { refresh, automatic } = job.step else {
            return Err("关注检查回执已过期".into());
        };
        self.lab_watch_authorized(job, refresh, automatic)?;
        let k = job.key;
        self.page(k.window, k.target, PageAction::Capture, Purpose::Lab(id), 0)?;
        if let Some(job) = self.lab.activity.watch.jobs.get_mut(&id) {
            job.step = if refresh {
                Step::Guard { automatic }
            } else {
                Step::Capture
            };
        }
        Ok(())
    }
    fn lab_watch_failure(&mut self, p: &Watch, message: &str, manual: bool) {
        if let Some(plan) = self
            .lab
            .config
            .work
            .watches
            .iter_mut()
            .find(|v| v.id == p.id && v.scope == p.scope)
        {
            plan.schedule.failed(now());
            plan.blocked = true;
            if manual {
                plan.schedule.enabled = false;
            }
            self.lab
                .activity
                .watch
                .messages
                .insert(p.id, (Tone::Warn, short(message, 180)));
            let _ = self.lab_persist();
        }
    }
    fn lab_watch_error(&mut self, id: Id, message: impl AsRef<str>) {
        if let Some(job) = self.lab.activity.watch.jobs.remove(&id) {
            let manual = !matches!(job.step, Step::Reload { .. });
            self.lab_watch_failure(&job.plan, message.as_ref(), manual);
            self.lab
                .msg(job.key, short(message.as_ref(), 180), Tone::Warn);
            self.repaint();
        }
    }
    fn lab_watch_refresh(&mut self, id: Id) -> Fallible {
        let Some(job) = self.lab.activity.watch.jobs.get(&id) else {
            return Ok(());
        };
        if job.created.elapsed() > Duration::from_secs(45) {
            if matches!(job.step, Step::Saving) {
                return Err("保存结果尚未确认，请核对资料库再继续，不会自动重试写入".into());
            }
            return Err("检查超时，未替换原基准".into());
        }
        let Step::Reload { seen } = job.step else {
            return Ok(());
        };
        let t = original(self, &job.plan)?;
        if route(self, &job.plan)? != job.revision {
            return Err("刷新期间线路已变化".into());
        }
        if t.document == job.key.target.document || self.b.resolve(t)?.act.loading {
            return Ok(());
        }
        usable(self, t, false)?;
        match seen {
            Some((doc, _)) if doc != t.document => {
                return Err("刷新后再次导航，跳过本次检查".into());
            }
            Some((_, start)) if start.elapsed() >= Duration::from_millis(850) => {
                let win = job.key.window;
                self.page(win, t, PageAction::Capture, Purpose::Lab(id), 0)?;
                if let Some(j) = self.lab.activity.watch.jobs.get_mut(&id) {
                    j.key.target = t;
                    j.step = Step::Capture;
                }
            }
            None => {
                if let Some(j) = self.lab.activity.watch.jobs.get_mut(&id) {
                    j.step = Step::Reload {
                        seen: Some((t.document, Instant::now())),
                    };
                }
            }
            _ => {}
        }
        Ok(())
    }
    pub(super) fn lab_watch_reply(&mut self, id: Id, t: Target, data: Fallible<serde_json::Value>) {
        let outcome = (|| -> Fallible {
            let job = self
                .lab
                .activity
                .watch
                .jobs
                .get(&id)
                .ok_or("本次检查已停止")?;
            if job.key.target != t
                || route(self, &job.plan)? != job.revision
                || original(self, &job.plan)? != t
            {
                return Err("身份、原文档或线路已改变".into());
            }
            usable(self, t, false)?;
            let input = data?;
            let login = input["login_required"]
                .as_bool()
                .ok_or("当前引擎未能核对验证表单，跳过本次检查")?;
            if login || input["sensitive"] != false || input["ok"] != true {
                return Err("当前页面含敏感内容、身份验证或未完整加载，原基准保持不变".into());
            }
            if let Step::Guard { automatic } = job.step {
                self.lab_watch_authorized(job, true, automatic)?;
                if input["url"].as_str() != Some(job.plan.url.as_str()) {
                    return Err("刷新前原网址发生变化，未继续".into());
                }
                self.act(t.tab, Action::Reload)?;
                if let Some(j) = self.lab.activity.watch.jobs.get_mut(&id) {
                    j.step = Step::Reload { seen: None };
                }
                return Ok(());
            }
            if !matches!(job.step, Step::Capture) {
                return Err("页面状态已变化，本次不比较".into());
            }
            let cap = Capture::from_event(scope(t), t.tab, t.document, &input).map_err(err)?;
            let status = self.b.resolve(t)?.act.status;
            let plan = job.plan.clone();
            let approved = job.approved.clone();
            let tx = self.lab.activity.watch.queue.tx.clone();
            self.store.run(0, id, move |db| {
                let result = (|| -> Fallible<Event> {
                    if !approved.load(std::sync::atomic::Ordering::Acquire) {
                        return Err("页面已受保护，本轮检查停止".into());
                    }
                    let sample = plan.region.capture(
                        &plan.url,
                        Page {
                            url: &cap.url,
                            title: &cap.title,
                            text: &cap.text,
                            status,
                            get: true,
                            login_required: login,
                            truncated: cap.truncated,
                        },
                    )?;
                    if plan.source == 0 {
                        check_site(db, &plan)?;
                        let row = Record {
                            scope: plan.scope,
                            kind: RecordKind::Source,
                            title: plan.name,
                            url: plan.url,
                            body: sample,
                            folder: "关注基准".into(),
                            tab: t.tab,
                            document: t.document,
                            ..Default::default()
                        };
                        if !approved.load(std::sync::atomic::Ordering::Acquire) {
                            return Err("页面已受保护，未保存此次基准".into());
                        }
                        Ok(Event::Saved(db.save(&row).map_err(err)?))
                    } else {
                        let before = read(db, &plan)?;
                        let diff = plan.region.compare(&before.body, &sample)?;
                        Ok(Event::Compared(Proposal {
                            ticket: id,
                            before,
                            after: sample,
                            diff,
                        }))
                    }
                })();
                let _ = tx.send((id, result));
                Ok(Update::Lab(serde_json::Value::Null))
            })?;
            if let Some(j) = self.lab.activity.watch.jobs.get_mut(&id) {
                j.step = if j.plan.source == 0 {
                    Step::Saving
                } else {
                    Step::Checking
                };
            }
            Ok(())
        })();
        if let Err(e) = outcome {
            self.lab_watch_error(id, e)
        }
    }
    fn lab_read_watch(&mut self, k: Key, p: Watch) -> Fallible {
        let tx = self.lab.activity.watch.queue.tx.clone();
        let id = self.lab_watch_new_job(k, p.clone(), Step::Reading, 0)?;
        if let Err(e) = self.store.run(0, id, move |db| {
            let _ = tx.send((id, read(db, &p).map(Event::Read)));
            Ok(Update::Lab(serde_json::Value::Null))
        }) {
            self.lab.activity.watch.jobs.remove(&id);
            return Err(e);
        }
        Ok(())
    }
    fn lab_accept_watch(&mut self, k: Key, p: Watch) -> Fallible {
        let tx = self.lab.activity.watch.queue.tx.clone();
        let result = self
            .lab
            .activity
            .watch
            .results
            .get(&p.id)
            .ok_or("没有待核对的新版本")?;
        let old = result.before.clone();
        let sample = result.after.clone();
        let id = self.lab_watch_new_job(k, p.clone(), Step::Saving, 0)?;
        let approved = self.lab.activity.watch.jobs[&id].approved.clone();
        if let Err(e) = self.store.run(0, id, move |db| {
            let event = (|| -> Fallible<Event> {
                let mut base = read(db, &p)?;
                if base.version != old.version || base.digest() != old.digest() {
                    return Err("基准已更换，原样保留此次结果".into());
                }
                base.body = sample;
                if !approved.load(std::sync::atomic::Ordering::Acquire) {
                    return Err("页面已受保护，未替换基准".into());
                }
                Ok(Event::Saved(db.save(&base).map_err(err)?))
            })();
            let _ = tx.send((id, event));
            Ok(Update::Lab(serde_json::Value::Null))
        }) {
            self.lab.activity.watch.jobs.remove(&id);
            return Err(e);
        }
        Ok(())
    }
    fn lab_save_delta(&mut self, k: Key, p: Watch) -> Fallible {
        if self.lab.activity.watch.active(p.id)
            || self
                .lab
                .storage
                .values()
                .any(|v| matches!(v,Persistence::Save(key,None) if *key==k))
        {
            return Err("请先等待上一次保存结果".into());
        }
        let result = self
            .lab
            .activity
            .watch
            .results
            .get(&p.id)
            .ok_or("本次变化已处理")?;
        if !record_ok(&result.before, &p) {
            return Err("原始基准已变化，请重新比较".into());
        }
        let body = format!(
            "# {}\n\n原网址 {}\n\n基准版本 {} · 对比时间 {}\n\n{}",
            p.name,
            p.url,
            p.version,
            when(p.success),
            result.diff.markdown()
        );
        if body.len() > 4 * 1024 * 1024 {
            return Err("变化内容过长，请缩小范围后重新检查".into());
        }
        let op = self.ticket();
        self.store.run(k.window, op, move |db| {
            let base = read(db, &p)?;
            let row = Record {
                scope: p.scope,
                kind: RecordKind::Note,
                title: format!("网页变化 · {}", p.name),
                url: p.url,
                folder: "网页变化".into(),
                body,
                tab: base.tab,
                document: base.document,
                ..Default::default()
            };
            let record = db.save(&row).map_err(err)?;
            Ok(Update::Committed {
                operation: op,
                record,
            })
        })?;
        self.lab.storage.insert(op, Persistence::Save(k, None));
        Ok(())
    }
    fn lab_watch_record(&mut self, id: Id, event: Event) {
        if matches!(event, Event::Verified) {
            if let Err(reason) = self.lab_watch_verified(id) {
                self.lab_watch_error(id, reason);
            }
            return;
        }
        let Some(job) = self.lab.activity.watch.jobs.remove(&id) else {
            return;
        };
        let mut p = job.plan;
        if self.b.scope_private(p.scope) {
            return;
        }
        if matches!(event, Event::Compared(_))
            && (route(self, &p) != Ok(job.revision)
                || original(self, &p) != Ok(job.key.target)
                || !choose(self, p.scope, p.id).is_ok_and(|live| live == &p))
        {
            self.lab_watch_failure(&p, "比对期间身份、原页面、线路或基准变化，保留旧版本", true);
            return;
        }
        let state = &mut self.lab.activity.watch;
        let plans = &mut self.lab.config.work.watches;
        let at = plans
            .iter()
            .position(|v| v.id == p.id && v.scope == p.scope);
        if p.source != 0 && at.is_none() {
            return;
        }
        let message = match event {
            Event::Verified => return,
            Event::Saved(row) => {
                if row.id == 0
                    || row.version <= p.version
                    || row.private
                    || row.excluded
                    || row.scope != p.scope
                    || row.kind != RecordKind::Source
                    || row.url != p.url
                    || p.source != 0 && row.id != p.source
                {
                    self.lab_watch_failure(&p, "基准保存结果未能核对，暂停计划", true);
                    self.lab
                        .msg(job.key, "请到资料库检查此次保存的基准", Tone::Warn);
                    return;
                }
                if p.source != 0 {
                    self.research.revoke_source(p.source);
                }
                p.version = row.version;
                p.source = row.id;
                p.hash = row.digest();
                p.digest.acknowledge();
                p.pending_result = false;
                state.results.remove(&p.id);
                state.baseline.insert(p.id, row);
                "基准已保存，可在本项目资料库复核"
            }
            Event::Read(row) => {
                state.baseline.insert(p.id, row);
                self.repaint();
                return;
            }
            Event::Compared(output) => {
                if output.diff.unchanged() {
                    "指定范围未发现正文变化"
                } else {
                    state.results.insert(p.id, output);
                    p.digest.changed();
                    p.pending_result = true;
                    "已发现变化，等待人工核对"
                }
            }
        };
        p.success = now();
        p.schedule.reset(p.success);
        p.blocked = false;
        state.messages.insert(p.id, (Tone::Good, message.into()));
        if let Some(i) = at {
            plans[i] = p;
        } else {
            plans.push(p);
        }
        self.lab.msg(job.key, message, Tone::Good);
        let _ = self.lab_persist();
    }
    pub(super) fn lab_watch_tick(&mut self, automatic: bool) {
        if !self.life.interactive() {
            return;
        }
        while let Ok((id, outcome)) = self.lab.activity.watch.queue.rx.try_recv() {
            match outcome {
                Ok(event) => self.lab_watch_record(id, event),
                Err(e) => self.lab_watch_error(id, e),
            }
        }
        let state = &mut self.lab.activity.watch;
        let ids = state.jobs.keys().copied().collect::<Vec<_>>();
        for id in ids {
            if let Err(e) = self.lab_watch_refresh(id) {
                self.lab_watch_error(id, e)
            }
        }
        if !automatic
            || self.lab.config.work.watches.is_empty()
            || self
                .lab
                .activity
                .watch
                .last
                .is_some_and(|t| t.elapsed() < Duration::from_secs(5))
        {
            return;
        }
        self.lab.activity.watch.last = Some(Instant::now());
        let time = now();
        let hour = time::OffsetDateTime::now_local().ok().map(|t| t.hour());
        let mut notices = vec![];
        let mut due = vec![];
        let state = &self.lab.activity.watch;
        for p in &mut self.lab.config.work.watches {
            if self.b.scope_private(p.scope)
                || self.lab.config.work.paused.contains(&p.scope)
                || state.active(p.id)
            {
                continue;
            }
            if let Some(changes) = p.digest.take(time, hour) {
                notices.push((p.tab, changes));
            }
            if state.results.contains_key(&p.id) {
                continue;
            }
            if let Trigger::ReadOnce(_) = p.schedule.poll(time) {
                due.push(p.clone());
            }
        }
        if !due.is_empty() || !notices.is_empty() {
            let _ = self.lab_persist();
        }
        for (tab, n) in notices {
            let win = self.window_for(tab);
            self.notify(
                win,
                crate::runtime::Notice::Message(format!("网页关注有 {n} 项变化待核对")),
            );
        }
        for p in due {
            if let Err(e) = self.lab_watch_start(p.clone(), true, true) {
                let manual = original(self, &p).is_err() || route(self, &p).is_err();
                self.lab_watch_failure(&p, &e, manual);
            }
        }
    }
}

fn card(c: &Core, p: &Watch, m: &mut Panel) {
    let state = &c.lab.activity.watch;
    m.button(
        "◷",
        short(&p.name, 27),
        if state.active(p.id) {
            "检查中"
        } else if state.results.contains_key(&p.id) {
            "待核对"
        } else if p.schedule.enabled {
            "已计划"
        } else {
            "手动"
        },
        cmd(A::Go(Section::WatchDetail(p.id))),
    );
    let time = if p.success > 0 {
        when(p.success)
    } else {
        "暂无".into()
    };
    m.label(format!("最近成功 {time} · 基准版本 {}", p.version));
    if let Some((tone, msg)) = state.messages.get(&p.id) {
        m.explain(msg, *tone)
    }
}
pub(super) fn tasks(c: &Core, s: Scope, m: &mut Panel, category: u8) -> usize {
    let state = &c.lab.activity.watch;
    let mut n = 0;
    for p in c.lab.config.work.watches.iter().filter(|p| p.scope == s) {
        let group = if state.active(p.id) {
            2
        } else if state.results.contains_key(&p.id) || p.blocked {
            1
        } else {
            3
        };
        if group == category {
            card(c, p, m);
            n += 1;
        }
    }
    n
}
impl Shell {
    pub(super) fn lab_watch_action(
        &mut self,
        c: &mut Core,
        k: Key,
        e: E,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let s = k.scope();
        match e {
            E::Open => self.lab_go(Section::Watches),
            E::New(minutes) => {
                usable(c, k.target, false)?;
                self.lab_ui.task_ui.watch = Form::default();
                let name = if minutes == 1440 {
                    "每日更新检查"
                } else {
                    "网站更新监控"
                };
                self.set(Field::Lab(14), name, w, cx);
                self.set(Field::Lab(5), minutes.to_string(), w, cx);
                self.set(Field::Lab(32), "22", w, cx);
                self.set(Field::Lab(33), "8", w, cx);
                for i in [29, 30, 31] {
                    self.set(Field::Lab(i), "", w, cx);
                }
                self.lab_go(Section::WatchNew);
            }
            E::SkipTime => self.lab_ui.task_ui.watch.skip_time ^= true,
            E::Preview => {
                if c.lab.config.work.watches.len() >= 64 {
                    return Err("本机最多 64 项关注".into());
                }
                usable(c, k.target, false)?;
                let env = c.b.env(s.environment).ok_or("原环境已关闭")?;
                let region = Region {
                    starts_with: self.text(Field::Lab(29), cx).trim().into(),
                    ends_before: self.text(Field::Lab(30), cx).trim().into(),
                    ignore_lines: self
                        .text(Field::Lab(31), cx)
                        .split('|')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(String::from)
                        .collect(),
                    ignore_timestamps: self.lab_ui.task_ui.watch.skip_time,
                };
                region.validate()?;
                let schedule = Schedule::new(
                    number(&self.text(Field::Lab(5), cx), "检查间隔")?,
                    now(),
                    Risk::Read,
                )?;
                let mut notice = Digest::default();
                notice.from_hour = number(&self.text(Field::Lab(32), cx), "静默开始时间")?;
                notice.until_hour = number(&self.text(Field::Lab(33), cx), "静默结束时间")?;
                let route = digest(&env.proxy);
                let url = ordinary_url(&c.b.resolve(k.target)?.url)?;
                let p = Watch {
                    id: c.b.allocate(),
                    scope: s,
                    tab: k.target.tab,
                    name: self.text(Field::Lab(14), cx).trim().into(),
                    url,
                    route,
                    region,
                    schedule,
                    digest: notice,
                    source: 0,
                    version: 0,
                    hash: String::new(),
                    success: 0,
                    blocked: false,
                    pending_result: false,
                };
                if !p.valid() {
                    return Err("请核对任务名、检查周期或静默时间".into());
                }
                self.lab_ui.task_ui.watch.preview = Some(p);
                self.lab_go(Section::WatchPreview);
            }
            E::Start => {
                let plan = self
                    .lab_ui
                    .task_ui
                    .watch
                    .preview
                    .as_ref()
                    .ok_or("需先确认基准范围")?
                    .clone();
                if plan.scope != s || original(c, &plan)? != k.target {
                    return Err("原页面已变化，请重新预览".into());
                }
                if c.lab
                    .config
                    .work
                    .watches
                    .iter()
                    .any(|v| v.scope == s && v.url == plan.url && v.region == plan.region)
                {
                    return Err("同样的网页范围已在关注列表中".into());
                }
                c.lab_watch_start(plan, false, false)?;
                self.lab_ui.task_ui.watch.preview = None;
                self.lab_reset(Section::Watches);
            }
            E::Check(id) | E::Reload(id) => {
                let p = choose(c, s, id)?.clone();
                c.lab_watch_start(p, e == E::Reload(id), false)?;
            }
            E::Pause(id) | E::Resume(id) | E::Bind(id) => {
                let mut p = choose(c, s, id)?.clone();
                if c.lab.activity.watch.active(id) {
                    return Err("请先完成或取消本次检查".into());
                }
                p.schedule.enabled = e == E::Resume(id);
                if p.schedule.enabled || e == E::Bind(id) {
                    usable(c, k.target, p.schedule.enabled)?;
                    if c.b.resolve(k.target)?.url != p.url {
                        return Err("请从同环境的原网址显式恢复计划".into());
                    }
                    p.tab = k.target.tab;
                    p.route = digest(&c.b.env(s.environment).ok_or("原环境已关闭")?.proxy);
                    route(c, &p)?;
                    p.schedule.reset(now());
                    p.blocked = false;
                }
                let old = c
                    .lab
                    .config
                    .work
                    .watches
                    .iter_mut()
                    .find(|v| v.scope == s && v.id == id)
                    .ok_or("该项目已结束")?;
                *old = p;
                c.lab_persist()?;
            }
            E::Cancel(id) => {
                choose(c, s, id)?;
                let (&key, j) = c
                    .lab
                    .activity
                    .watch
                    .jobs
                    .iter()
                    .find(|(_, v)| v.plan.id == id)
                    .ok_or("检查已结束")?;
                if matches!(j.step, Step::Saving) {
                    return Err("本地保存已提交，等待确认写入结果".into());
                }
                if matches!(j.step, Step::Reload { .. })
                    && c.b.resolve(j.key.target).is_ok_and(|t| t.act.loading)
                {
                    let _ = c.act(j.key.target.tab, Action::Stop);
                }
                c.lab.activity.watch.jobs.remove(&key);
                c.lab
                    .activity
                    .watch
                    .messages
                    .insert(id, (Tone::Warn, "本次检查已停止，未改动基准".into()));
            }
            E::Unfollow(id) => {
                choose(c, s, id)?;
                let state = &mut c.lab.activity.watch;
                if state.active(id) {
                    return Err("请先结束本次检查".into());
                }
                state.baseline.remove(&id);
                state.results.remove(&id);
                state.messages.remove(&id);
                c.lab.config.work.watches.retain(|v| v.id != id);
                c.lab_persist()?;
                self.lab_reset(Section::Watches);
                c.lab
                    .msg(k, "已取消关注。原有资料仍保留在项目资料库中", Tone::Good);
            }
            E::Baseline(id) => {
                let p = choose(c, s, id)?.clone();
                c.lab.activity.watch.baseline.remove(&id);
                c.lab_read_watch(k, p)?;
                self.lab_ui.task_ui.watch.page = 0;
                self.lab_go(Section::WatchText(id, 0));
            }
            E::Accept(id) => {
                let p = choose(c, s, id)?.clone();
                c.lab_accept_watch(k, p)?;
            }
            E::SaveDelta(id) => {
                let p = choose(c, s, id)?.clone();
                c.lab_save_delta(k, p)?;
            }
            E::Reject(id) => {
                choose(c, s, id)?;
                if c.lab.activity.watch.active(id) {
                    return Err("该项正等待本机写入结果".into());
                }
                c.lab.activity.watch.results.remove(&id);
                if let Some(p) = c
                    .lab
                    .config
                    .work
                    .watches
                    .iter_mut()
                    .find(|p| p.scope == s && p.id == id)
                {
                    p.digest.acknowledge();
                    p.pending_result = false;
                }
                c.lab_persist()?;
                c.lab
                    .activity
                    .watch
                    .messages
                    .insert(id, (Tone::Subtle, "已保留原基准，下次仍与该版比较".into()));
            }
            E::Choose(id, ticket) => {
                choose(c, s, id)?;
                if !c
                    .lab
                    .activity
                    .watch
                    .results
                    .get(&id)
                    .is_some_and(|v| v.ticket == ticket)
                {
                    return Err("这批变化已过期".into());
                }
                let form = &mut self.lab_ui.task_ui.watch;
                form.change_ticket = ticket;
                form.page = 0;
                form.selected.clear();
                self.lab_go(Section::WatchText(id, 3));
            }
            E::Select(id, ticket, index) => {
                choose(c, s, id)?;
                let form = &mut self.lab_ui.task_ui.watch;
                if form.change_ticket != ticket
                    || self.lab_ui.section != Section::WatchText(id, 3)
                    || c.lab
                        .activity
                        .watch
                        .results
                        .get(&id)
                        .filter(|v| v.ticket == ticket)
                        .and_then(|v| v.row(index))
                        .is_none()
                {
                    return Err("这批变化已过期".into());
                }
                if !form.selected.remove(&index) {
                    if form.selected.len() >= 60 {
                        return Err("每次至多选择 60 行".into());
                    }
                    form.selected.insert(index);
                }
            }
            E::Attach(id, ticket, subset) => {
                let p = choose(c, s, id)?.clone();
                let next = c
                    .lab
                    .activity
                    .watch
                    .results
                    .get(&id)
                    .filter(|v| {
                        v.ticket == ticket
                            && v.before.id == p.source
                            && v.before.version == p.version
                    })
                    .ok_or("没有待核对差异")?;
                if c.lab.activity.watch.active(id)
                    || c.b.resolve(k.target).is_err()
                    || self.context_tab(&c.b).map(|t| t.target()) != Some(k.target)
                {
                    return Err("页面或基准正在变化，请重新核对".into());
                }
                let changes = if subset {
                    if self.lab_ui.section != Section::WatchText(id, 3) {
                        return Err("请回到逐行核对".into());
                    }
                    next.selected_markdown(&self.lab_ui.task_ui.watch)?
                } else {
                    if self.lab_ui.section != Section::WatchDetail(id) {
                        return Err("请回到原关注项".into());
                    }
                    next.diff.markdown()
                };
                let stamp = Stamp {
                    id: p.source,
                    version: p.version,
                    hash: p.hash,
                    history: false,
                    local_origin: memory::attached(&next.before).local_origin,
                };
                let item = Material::text(
                    p.source,
                    Target {
                        tab: 0,
                        document: p.version,
                        ..k.target
                    },
                    &p.name,
                    &p.url,
                    &changes,
                )
                .version(p.version)
                .kind(Kind::Note);
                c.lab_attach(
                    k,
                    Paper {
                        item,
                        stamp: Some(stamp),
                        thumbnail: None,
                    },
                )?;
                self.lab_reset(Section::Home);
                c.lab.msg(
                    k,
                    if subset {
                        "所选变化已加入草稿，尚未发送"
                    } else {
                        "全部变化已加入草稿，尚未发送"
                    },
                    Tone::Good,
                );
            }
            E::Page(i) => self.lab_ui.task_ui.watch.page = i,
        }
        Ok(())
    }
    pub(super) fn lab_watches(&self, c: &Core, k: Key, page: Section, m: &mut Panel) {
        let form = &self.lab_ui.task_ui.watch;
        let state = &c.lab.activity.watch;
        m.title = "网页关注".into();
        match page {
            Section::Watches => {
                m.keys([
                    ("关注本页", watch(E::New(60)), true),
                    ("每日更新检查", watch(E::New(1440)), false),
                ]);
                m.explain("保存本地基准后可手动检查。自动检查需要单独开启，使用原标签及身份，不会另开页面。",Tone::Subtle);
                for p in c
                    .lab
                    .config
                    .work
                    .watches
                    .iter()
                    .filter(|v| v.scope == k.scope())
                {
                    card(c, p, m)
                }
                if state
                    .jobs
                    .values()
                    .any(|j| j.plan.scope == k.scope() && j.plan.source == 0)
                {
                    m.status("正在建立基准", Tone::Accent)
                }
                m.key("任务中心", cmd(A::Go(Section::Tasks)));
                m.key("工作流", cmd(A::Go(Section::Workflows)));
            }
            Section::WatchNew => {
                m.section("关注范围");
                m.input(Field::Lab(14));
                m.explain(
                    "起止都留空时比较整页正文。局部关注请用范围内唯一的原文作为起点，可另设终点。",
                    Tone::Subtle,
                );
                for i in [29, 30, 31] {
                    m.input(Field::Lab(i));
                }
                m.toggle("比较时忽略日期与时间戳", form.skip_time, watch(E::SkipTime));
                m.section("可选计划");
                m.label("检查周期，单位为分钟");
                m.input(Field::Lab(5));
                m.label("静默时段 · 本地整点，0 至 23");
                m.input(Field::Lab(32));
                m.input(Field::Lab(33));
                m.action("预览关注范围", watch(E::Preview));
            }
            Section::WatchPreview => {
                let Some(p) = form.preview.as_ref() else {
                    return;
                };
                m.section(short(&p.name, 30));
                m.paragraph(&p.url);
                if p.region.starts_with.is_empty() {
                    m.label("页面全部正文")
                } else {
                    m.paragraph(format!(
                        "从「{}」开始，至「{}」之前",
                        p.region.starts_with,
                        if p.region.ends_before.is_empty() {
                            "文末"
                        } else {
                            &p.region.ends_before
                        }
                    ))
                }
                if !p.region.ignore_lines.is_empty() {
                    m.paragraph(format!(
                        "比较时忽略含有下列文字的行\n{}",
                        p.region.ignore_lines.join("、")
                    ))
                }
                m.label(if p.region.ignore_timestamps {
                    "比较时忽略时间戳"
                } else {
                    "保留所有时间戳"
                });
                m.explain("只保存当前页原文到本项目。请确认选择了可保存的公开内容。遇到登录验证、结构变化或未完整加载时跳过。",Tone::Warn);
                m.key("保存本地基准 · 暂不开启计划", watch(E::Start));
            }
            Section::WatchDetail(id) => {
                let Ok(p) = choose(c, k.scope(), id) else {
                    return;
                };
                m.section(short(&p.name, 36));
                m.paragraph(&p.url);
                if let Some((tone, text)) = state.messages.get(&id) {
                    m.explain(text, *tone)
                }
                m.key(
                    &format!("查看原文基准 · 版本 {}", p.version),
                    watch(E::Baseline(id)),
                );
                m.label(format!(
                    "上次成功  {}  ·  连续失败 {} 次",
                    when(p.success),
                    p.schedule.failures
                ));
                if let Some(delta) = state.results.get(&id) {
                    m.section(format!(
                        "移除 {} 行 · 新增 {} 行",
                        delta.diff.removed.len(),
                        delta.diff.added.len()
                    ));
                    m.keys([
                        control("查看逐行变化", A::Go(Section::WatchText(id, 1)), false),
                        control("核对新原文", A::Go(Section::WatchText(id, 2)), false),
                    ]);
                    m.keys([
                        ("保留原版", watch(E::Reject(id)), false),
                        ("接受新基准", watch(E::Accept(id)), true),
                    ]);
                    m.key("另存变化为本地笔记", watch(E::SaveDelta(id)));
                    m.key("挑选变化加入研究草稿", watch(E::Choose(id, delta.ticket)));
                    m.key(
                        "将全部变化加入草稿",
                        watch(E::Attach(id, delta.ticket, false)),
                    );
                } else if state.active(id) {
                    m.key("停止本次检查", watch(E::Cancel(id)))
                } else {
                    m.keys([
                        ("检查已加载页面", watch(E::Check(id)), false),
                        ("刷新原页并检查", watch(E::Reload(id)), false),
                    ]);
                    if (original(c, p).is_err() || route(c, p).is_err())
                        && c.b.resolve(k.target).is_ok_and(|tab| tab.url == p.url)
                    {
                        m.key("改用本页与当前线路，保持手动", watch(E::Bind(id)));
                    }
                }
                m.section("定时只读检查");
                m.label(format!(
                    "每 {} 分钟 · 静默 {} 至 {} 点",
                    p.schedule.interval(),
                    p.digest.from_hour,
                    p.digest.until_hour
                ));
                if p.schedule.enabled {
                    m.label(format!(
                        "下次 {}  ·  合并跳过 {} 次",
                        when(p.schedule.next()),
                        p.schedule.skip_count
                    ));
                    m.key("暂停计划", watch(E::Pause(id)));
                } else {
                    m.explain("仅对当前明确允许的公开网址开启。浏览器运行时使用原身份和线路刷新原标签，可能携带该站 Cookie。仅限后台标签。需登录、正在阅读或存在输入时跳过，不会自动发给模型。",Tone::Warn);
                    m.key("允许此页按计划检查", watch(E::Resume(id)));
                }
                m.danger("取消关注，保留存档", watch(E::Unfollow(id)));
            }
            Section::WatchText(id, kind) => {
                if choose(c, k.scope(), id).is_err() {
                    return;
                }
                if kind == 3 {
                    let Some(proposal) = state
                        .results
                        .get(&id)
                        .filter(|v| v.ticket == form.change_ticket)
                    else {
                        m.status("这批变化已过期，请返回原关注项", Tone::Warn);
                        return;
                    };
                    let ticket = proposal.ticket;
                    let count = proposal.diff.added.len() + proposal.diff.removed.len();
                    const STEP: usize = 6;
                    let pages = count.div_ceil(STEP).max(1);
                    let pos = form.page.min(pages - 1);
                    m.title = "挑选变化".into();
                    m.label(format!(
                        "已选 {} 行 · 第 {} / {} 页",
                        form.selected.len(),
                        pos + 1,
                        pages
                    ));
                    if !form.selected.is_empty() {
                        m.action("只将所选变化加入草稿", watch(E::Attach(id, ticket, true)))
                    }
                    if pages > 1 {
                        m.keys([
                            ("上一页", watch(E::Page(pos.saturating_sub(1))), false),
                            ("下一页", watch(E::Page((pos + 1).min(pages - 1))), false),
                        ]);
                    }
                    for i in pos * STEP..((pos + 1) * STEP).min(count) {
                        let Some((added, (line, text))) = proposal.row(i) else {
                            continue;
                        };
                        let on = form.selected.contains(&i);
                        m.button(
                            if on { "✓" } else { "○" },
                            format!("{} · 第 {} 行", if added { "新增" } else { "移除" }, line),
                            if on { "移出" } else { "选中" },
                            watch(E::Select(id, ticket, i)),
                        );
                        m.paragraph(text)
                    }
                    return;
                }
                let text = match kind {
                    0 => state.baseline.get(&id).map(|r| r.body.clone()),
                    1 => state.results.get(&id).map(|v| v.diff.markdown()),
                    _ => state.results.get(&id).map(|v| v.after.clone()),
                };
                if let Some(text) = text {
                    compose::pages(m, &text, form.page, |n| watch(E::Page(n)))
                } else if state.active(id) {
                    m.status("正在读取本机基准", Tone::Subtle)
                } else {
                    m.status("暂时无法获取内容，原资料未被覆盖", Tone::Warn)
                }
            }
            _ => {}
        }
    }
}

impl Core {
    pub(crate) fn attention_watches(&self, s: Scope) -> Vec<&str> {
        let results = &self.lab.activity.watch.results;
        self.lab
            .config
            .work
            .watches
            .iter()
            .filter(|p| {
                p.scope == s && !p.blocked && (p.pending_result || results.contains_key(&p.id))
            })
            .map(|p| p.name.as_str())
            .collect()
    }
}
