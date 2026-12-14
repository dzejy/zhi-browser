//! Project task roll-up and local, deterministic work. Captures, model
//! submissions, saved copies and manual control all keep separate lifetimes.
use super::*;
mod checkpoint;
mod rules;
mod watch;
mod workflow;
use zhi_intelligence::rules::Rule;
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Preferences {
    paused: Vec<Scope>,
    books: Vec<(Scope, Vec<Rule>)>,
    watches: Vec<watch::Watch>,
    recipes: Vec<workflow::Saved>,
    weekly: Vec<(Scope, zhi_intelligence::work::Schedule)>,
    checkpoints: Vec<checkpoint::Checkpoint>,
}
#[derive(Default)]
pub(super) struct Activity {
    pub config_locked: bool,
    seen: HashSet<Target>,
    rules: rules::State,
    watch: watch::State,
    workflow: workflow::State,
}
#[derive(Default)]
pub(super) struct TaskView {
    filter: u8,
    rule: rules::Form,
    watch: watch::Form,
    workflow: workflow::Form,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActivityAction {
    Acknowledge(Id),
    Filter(u8),
    Refresh,
    Pause,
    Rule(rules::RuleAction),
    Watch(watch::Edit),
    Flow(workflow::Edit),
    Organize,
    Save,
}
use ActivityAction as L;
fn action(a: L) -> Intent {
    cmd(A::Activity(a))
}
impl Core {
    pub(super) fn lab_pause_workspace(&mut self, workspace: Id) {
        let work = &mut self.lab.config.work;
        let mut paused = HashSet::new();
        for (s, list) in &work.books {
            if s.workspace == workspace && list.iter().any(|r| r.enabled) {
                paused.insert(*s);
            }
        }
        for (s, timer) in &work.weekly {
            if s.workspace == workspace && timer.enabled {
                paused.insert(*s);
            }
        }
        self.lab.activity.seen.retain(|t| t.workspace != workspace);
        self.lab.activity.workflow.workspace_removed(workspace);
        self.lab.activity.rules.workspace_removed(workspace);
        self.lab
            .activity
            .watch
            .workspace_removed(workspace, &work.watches, &mut paused);
        let old = work.paused.len();
        for s in paused {
            if !work.paused.contains(&s) {
                work.paused.push(s);
            }
        }
        if old != work.paused.len()
            && let Err(e) = self.lab_persist()
        {
            self.error(1, format!("工作区已移除，自动任务暂停状态未写入。{e}"));
        }
    }
    pub fn lab_holds(&self, id: Id) -> bool {
        self.lab.activity.watch.holds(id) || self.lab_holds_without_watch(id)
    }
    pub(super) fn lab_restrict_activity(&mut self, tab: Id, scope: Scope) {
        self.lab.activity.rules.restrict(tab);
        self.lab.activity.workflow.restrict(tab, scope);
        if self
            .lab
            .activity
            .watch
            .restrict(tab, &mut self.lab.config.work.watches)
            && let Err(error) = self.lab_persist()
        {
            self.error(
                self.b.space(scope.workspace).map_or(0, |w| w.window),
                format!("受保护页面的跟踪已停止，暂停设置未能保存。{error}"),
            );
        }
    }
    fn lab_holds_without_watch(&self, id: Id) -> bool {
        self.lab.activity.workflow.holds(id)
            || self.lab.translation.holds(id)
            || self.lab.captures.values().any(|v| v.source.tab == id)
            || self.lab.queued.iter().any(|(_, v)| v.source.tab == id)
            || self
                .lab
                .images
                .iter()
                .any(|((k, _), source)| k.target.tab == id || *source == id)
            || self
                .lab
                .history
                .iter()
                .any(|r| !r.finished && (r.key.target.tab == id || r.source_tabs.contains(&id)))
            || self.lab.discovery.values().any(|v| v.target.tab == id)
            || self.lab.tests.values().any(|v| v.target.tab == id)
            || self
                .lab
                .storage
                .values()
                .any(|v| matches!(v,Persistence::Check(p)if p.key.target.tab==id))
    }
    pub(super) fn lab_init_activity(&mut self) {
        self.lab.activity.seen.clear();
        self.lab_prepare_checkpoints();
        self.lab_prepare_rules();
        self.lab_prepare_watches();
        self.lab_prepare_flows();
    }
    pub(super) fn lab_tick_activity(&mut self) {
        if self.shutting_down || self.lab.activity.config_locked || !self.life.interactive() {
            return;
        }
        self.lab
            .activity
            .seen
            .retain(|t| self.b.resolve(*t).is_ok());
        // A paused schedule still permits manual work. Drain its receipts
        // and timeouts without starting new timers, page or workspace rules.
        let automatic = self.life.automatic();
        self.lab_apply_rules(automatic);
        self.lab_watch_tick(automatic);
        self.lab_tick_flows(automatic);
    }
    pub(super) fn lab_pause_activity(&mut self) {
        self.lab.activity.rules.pause();
        self.lab.activity.watch.pause();
        self.lab.activity.workflow.pause();
    }
    pub(super) fn lab_stop_activity(&mut self) {
        self.lab.activity.seen.clear();
        self.lab.activity.rules = rules::State::default();
        self.lab.activity.watch = watch::State::default();
        self.lab.activity.workflow = workflow::State::default();
    }
    pub(super) fn lab_activity_result(
        &mut self,
        key: Id,
        target: Target,
        result: Fallible<serde_json::Value>,
    ) {
        if self.lab.activity.watch.waiting(key) {
            self.lab_watch_reply(key, target, result)
        } else {
            self.lab_rule_reply(key, target, result);
        }
    }
    /// A hidden shell does not process renderer reads, account approval or
    /// pending sends. Never strand these in a tray session waiting for UI.
    pub fn lab_can_background(&self) -> bool {
        self.lab.login.is_empty()
            && self.lab.indexes.values().all(|v| !v.busy())
            && self.lab.captures.is_empty()
            && self.lab.queued.is_empty()
            && self.lab.translation.busy() == 0
            && self.lab.activity.rules.pending_count() == 0
            && self.lab.activity.watch.busy() == 0
            && self.lab.activity.workflow.busy() == 0
            && self
                .lab
                .storage
                .values()
                .all(|v| matches!(v, Persistence::Save(..) | Persistence::Records(_)))
    }
    pub fn lab_busy(&self) -> usize {
        self.lab.history.iter().filter(|r| !r.finished).count()
            + self.lab.indexes.values().filter(|v| v.busy()).count()
            + self.lab.packages.busy()
            + self.lab.discovery.len()
            + self.lab.tests.len()
            + self.lab.login.len()
            + self.lab.captures.len()
            + self.lab.queued.len()
            + self.lab.images.len()
            + self.lab.files.len()
            + self.lab.translation.busy()
            + self.lab.activity.rules.pending_count()
            + self.lab.activity.watch.busy()
            + self.lab.activity.workflow.busy()
            + self
                .lab
                .storage
                .values()
                .filter(|v| !matches!(v, Persistence::Records(_)))
                .count()
    }
}
fn concern(r: &Run) -> bool {
    r.study
        .columns()
        .iter()
        .any(|v| matches!(v.state(), AiState::Failed | AiState::Paused) || v.uncertain())
}
fn category(r: &Run) -> u8 {
    if concern(r) {
        1
    } else if !r.finished {
        2
    } else {
        3
    }
}
fn section(m: &mut Panel, c: &Core, k: Key, filter: u8) {
    m.section(match filter {
        1 => "需要我处理",
        2 => "正在进行",
        _ => "最近完成",
    });
    let mut n = 0;
    if filter == 1 {
        n += checkpoint::tasks(c, k.scope(), m);
    }
    n += packages::tasks(c, k.scope(), filter, m);
    for r in c
        .lab
        .history
        .iter()
        .filter(|r| r.key.scope() == k.scope() && category(r) == filter)
    {
        let id = r.study.id();
        let total = r.study.columns().len();
        let done = r
            .study
            .columns()
            .iter()
            .filter(|v| v.state().is_terminal())
            .count();
        let completed = r
            .study
            .columns()
            .iter()
            .filter(|v| v.state() == AiState::Completed)
            .count();
        let index = r
            .study
            .columns()
            .iter()
            .position(|v| matches!(v.state(), AiState::Failed | AiState::Paused))
            .unwrap_or(0);
        let elapsed = if r.finished {
            r.study
                .columns()
                .iter()
                .filter_map(|v| v.event.as_ref())
                .map(|e| e.elapsed_ms)
                .max()
                .unwrap_or(0)
        } else {
            now().saturating_sub(r.started)
        };
        m.button(
            "◇",
            short(&r.title, 26),
            format!("成功 {completed}/{total}"),
            cmd(A::Go(Section::Answer(id, index))),
        );
        m.label(format!(
            "{} · {:.1} 秒 · {}",
            if r.finished {
                "已结束"
            } else {
                "正在接收"
            },
            elapsed as f64 / 1000.,
            if r.saved.is_some() {
                "已存档"
            } else {
                "仅本次会话"
            }
        ));
        if !r.finished {
            m.progress(done as f32 / total as f32, Tone::Accent);
            m.key("停止本轮", cmd(A::Cancel(id)));
        } else if checkpoint::pending(c, k.scope(), id) {
            m.explain(
                "有请求未收到明确回执，服务可能计费。请先查看原始任务和用量。",
                Tone::Warn,
            );
            m.key("已核对，移除跨重启提示", action(L::Acknowledge(id)));
        }
        n += 1;
    }
    if filter == 2 {
        for (&id, job) in c
            .lab
            .captures
            .iter()
            .filter(|(_, v)| v.key.scope() == k.scope())
        {
            m.button(
                "◌",
                format!("读取网页 · {} 秒", job.started.elapsed().as_secs()),
                "取消",
                cmd(A::CancelRead(id)),
            );
            n += 1;
        }
        for (id, g) in c
            .lab
            .queued
            .iter()
            .filter(|(_, g)| g.key.scope() == k.scope())
        {
            let label =
                c.b.resolve(g.source)
                    .map(|t| short(t.display(), 26))
                    .unwrap_or_else(|_| "原页已变化".into());
            m.button(
                "◌",
                format!("排队中 · {label}"),
                "取消",
                cmd(A::CancelRead(*id)),
            );
            n += 1;
        }
        for (&id, job) in c
            .lab
            .tests
            .iter()
            .filter(|(_, v)| scope(v.target) == k.scope())
        {
            m.button(
                "◌",
                format!("能力测试 · {} 秒", job.started.elapsed().as_secs()),
                "取消",
                cmd(A::Cancel(id)),
            );
            n += 1;
        }
        for (&id, job) in c
            .lab
            .discovery
            .iter()
            .filter(|(_, v)| scope(v.target) == k.scope())
        {
            m.button(
                "◌",
                format!("读取模型目录 · {} 秒", job.started.elapsed().as_secs()),
                "取消",
                cmd(A::Cancel(id)),
            );
            n += 1;
        }
        for (&id, job) in &c.lab.storage {
            match job {
                Persistence::Check(p) if p.key.scope() == k.scope() => {
                    m.button("◌", "复核原始资料", "取消", cmd(A::Cancel(id)));
                    n += 1;
                }
                Persistence::Save(key, _) if key.scope() == k.scope() => {
                    m.status("正在保存资料", Tone::Accent);
                    n += 1;
                }
                Persistence::Publish(key, ..) if key.scope() == k.scope() => {
                    m.status("正在核对来源并写入本机文件", Tone::Accent);
                    n += 1;
                }
                _ => {}
            }
        }
        for t in
            c.b.in_space(k.target.workspace)
                .filter(|t| t.scope() == k.scope())
        {
            if c.control.active(t.id) {
                m.button(
                    "◇",
                    format!("Agent · {}", short(t.display(), 22)),
                    "管理",
                    cmd(A::Agent(crate::control::Choice::Here(t.target()))),
                );
                n += 1;
            }
            if t.act.transferring {
                m.button("↓", "网页传输中", "查看", Intent::Tool(Tool::Downloads));
                n += 1;
            }
        }
    }
    n += watch::tasks(c, k.scope(), m, filter);
    n += workflow::tasks(c, k.scope(), m, filter);
    let counts = c.transfers.summary(k.scope());
    let count = match filter {
        1 => counts.1,
        2 => counts.0,
        _ => counts.2,
    };
    if count > 0 {
        m.button(
            "↓",
            format!("下载  ·  {count} 项"),
            "查看",
            Intent::Tool(Tool::Downloads),
        );
        n += 1;
    }
    if n == 0 {
        m.label("暂无任务");
    }
}
impl Shell {
    pub(super) fn lab_activity(&self, c: &Core, k: Key, page: Section, m: &mut Panel, _cx: &Cx) {
        match page {
            Section::Tasks => {
                let elegant = c.b.look(k.target.workspace).style == crate::prefs::Style::Elegant;
                if elegant {
                    m.button("", "新研究", "提问与取材", cmd(A::Overview));
                    m.button("", "工作流", "编辑和试跑", cmd(A::Go(Section::Workflows)));
                    m.button("", "个人规则", "条件与命中", cmd(A::Go(Section::Rules)));
                    m.button(
                        "",
                        "网页关注",
                        "检查变化",
                        action(L::Watch(watch::Edit::Open)),
                    );
                    m.line();
                    m.section("项目任务");
                } else {
                    m.keys([
                        control("新研究", A::Overview, false),
                        control("工作流", A::Go(Section::Workflows), false),
                        control("个人规则", A::Go(Section::Rules), false),
                    ]);
                    m.key("网页关注", action(L::Watch(watch::Edit::Open)));
                }
                let filter = self.lab_ui.task_ui.filter;
                m.chips(
                    ["全部", "待核对", "进行中", "已结束"]
                        .into_iter()
                        .enumerate()
                        .map(|(i, v)| (v.into(), action(L::Filter(i as u8)), filter == i as u8))
                        .collect(),
                    4,
                );
                for f in 1..=3 {
                    if filter == 0 || f == filter {
                        section(m, c, k, f);
                    }
                }
                m.section("本地任务存档");
                if let Some(rows) = c.lab.saved.get(&k.scope()) {
                    for item in rows {
                        m.button(
                            "›",
                            short(&item.title, 30),
                            format!("版本 {}", item.version),
                            cmd(A::Go(Section::Saved(item.id))),
                        );
                    }
                }
                m.key("刷新存档", action(L::Refresh));
                m.tool(Tool::Downloads);
                m.tool(Tool::Translate);
                m.tool(Tool::Agent);
                m.tool(Tool::Library);
                m.danger("结束本项目所有研究批次", cmd(A::StopAll));
            }
            Section::Rules
            | Section::RuleEdit
            | Section::RuleTrial
            | Section::RuleImport
            | Section::RuleHits
            | Section::RuleReading => self.lab_rules(c, k, page, m, _cx),
            Section::Watches
            | Section::WatchDetail(_)
            | Section::WatchText(..)
            | Section::WatchNew
            | Section::WatchPreview => self.lab_watches(c, k, page, m),
            Section::Workflows
            | Section::ChainEdit
            | Section::ChainTrial
            | Section::ChainStatus(_)
            | Section::FlowReport(_) => self.lab_flow_panel(c, k, page, m),
            _ => {}
        }
    }
    pub(super) fn lab_activity_action(
        &mut self,
        c: &mut Core,
        k: Key,
        a: L,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        match a {
            L::Filter(id) => self.lab_ui.task_ui.filter = id.min(3),
            L::Acknowledge(id) => c.lab_acknowledge_checkpoint(k.scope(), id)?,
            L::Rule(edit) => self.lab_edit_rule(c, k, edit, w, cx)?,
            L::Watch(edit) => self.lab_watch_action(c, k, edit, w, cx)?,
            L::Refresh => self.lab_read_saved(c, k)?,
            L::Pause => {
                let paused = &mut c.lab.config.work.paused;
                if paused.contains(&k.scope()) {
                    paused.retain(|v| *v != k.scope())
                } else {
                    paused.push(k.scope())
                }
                c.lab_persist()?;
            }
            L::Flow(e) => self.lab_edit_flow(c, k, e, w, cx)?,
            L::Organize => self.lab_go(Section::Materials),
            L::Save => self.lab_draft_action(c, k, compose::DraftAction::SaveLocal, w, cx)?,
        }
        Ok(())
    }
}
