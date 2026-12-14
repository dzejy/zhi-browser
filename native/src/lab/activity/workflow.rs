//! Local command chains. A run is a bounded, one-shot operation rechecked
//! against the exact trial. Polling only observes tab readiness; it never
//! issues a second navigation, writes a note or activates a page on its own.
use super::*;
use crate::model::Life;
use zhi_intelligence::work::{Follow, Plan as Trial, Recipe, Risk, Schedule, Trigger, weekly};
const WEEK: u64 = 7 * 24 * 60;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Saved {
    id: Id,
    owner: Scope,
    recipe: Recipe,
}
#[derive(Default)]
pub(super) struct Form {
    pair: bool,
    stacked: bool,
    follow: Option<Follow>,
    trial: Option<Preview>,
}
#[derive(Clone)]
struct Preview {
    nonce: Id,
    key: Key,
    at: Instant,
    revision: u64,
    generation: u64,
    plan: Trial,
}
struct Run {
    id: Id,
    owner: Scope,
    at: Instant,
    revision: u64,
    plan: Trial,
    tabs: Vec<Id>,
    outcome: Option<Fallible<Vec<Target>>>,
    took_ms: u64,
}
struct Report {
    id: Id,
    title: String,
    body: String,
    stale: bool,
    stamps: Vec<Stamp>,
}
#[derive(Default)]
pub(super) struct State {
    runs: VecDeque<Run>,
    collecting: HashMap<Scope, (Id, Instant)>,
    reports: HashMap<(Scope, bool), Report>,
    last: Option<Instant>,
}
impl State {
    pub(super) fn restrict(&mut self, tab: Id, scope: Scope) {
        // Live-page readiness includes per-tab flags. The separate weekly
        // report uses saved bookmarks only and must not be discarded here.
        self.reports.remove(&(scope, false));
        for r in self.runs.iter_mut().filter(|r| r.tabs.contains(&tab)) {
            r.took_ms = r.at.elapsed().as_millis() as u64;
            r.outcome = Some(Err("有页面进入受保护状态，任务已停止".into()));
        }
    }
    pub(super) fn pause(&mut self) {
        self.collecting.clear();
        for r in self.runs.iter_mut().filter(|r| r.outcome.is_none()) {
            r.took_ms = r.at.elapsed().as_millis() as u64;
            r.outcome = Some(Err(
                "工作流已暂停。已打开的标签保留，本轮不会重新打开。".into()
            ));
        }
    }
    pub(super) fn workspace_removed(&mut self, id: Id) {
        self.collecting.retain(|s, _| s.workspace != id);
        self.reports.retain(|(s, _), _| s.workspace != id);
        self.runs.retain(|r| r.owner.workspace != id);
    }
    pub(super) fn busy(&self) -> usize {
        self.collecting.len() + self.runs.iter().filter(|r| r.outcome.is_none()).count()
    }
    pub(super) fn holds(&self, id: Id) -> bool {
        self.runs
            .iter()
            .any(|r| r.outcome.is_none() && r.tabs.contains(&id))
    }
    fn run(&self, s: Scope, id: Id) -> Fallible<&Run> {
        self.runs
            .iter()
            .find(|r| r.id == id && r.owner == s)
            .ok_or_else(|| "工作流已离开本机暂存".into())
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Edit {
    Start,
    FromObservation(Id),
    Pair,
    Stack,
    Follow(Follow),
    Trial,
    Save(Id),
    Dispatch(Id),
    Saved(Id),
    Named(String),
    Remove(Id),
    Cancel(Id),
    Continue(Id),
    Weekly,
    WeeklySchedule(bool),
    Release,
    Report(bool),
    SaveReport(Id, bool),
}
use Edit as E;
pub(super) fn flow(e: E) -> Intent {
    action(L::Flow(e))
}
fn try_plan(c: &Core, k: Key, recipe: &Recipe) -> Fallible<(u64, Trial)> {
    let s = k.scope();
    if c.shutting_down
        || c.b.scope_private(s)
        || c.lab.activity.config_locked
        || c.b
            .space(s.workspace)
            .is_none_or(|ws| ws.environment != s.environment || ws.window != k.window)
        || c.b
            .current(s.workspace)
            .is_none_or(|t| t.target() != k.target)
    {
        return Err("请回到原工作区和页面后重新试算".into());
    }
    if c.lab.config.work.paused.contains(&s) {
        return Err("本项目规则和命令链已暂停".into());
    }
    let env =
        c.b.env(s.environment)
            .filter(|e| e.ready())
            .ok_or("原线路未就绪")?;
    let resolved = recipe.plan(
        c.b.in_space(s.workspace)
            .filter(|t| t.scope() == s)
            .map(|t| {
                let allowed = t.durable()
                    && !t.act.restricted
                    && !t.act.dirty
                    && !t.act.controlled
                    && !t.act.transferring
                    && !c.control.active(t.id)
                    && t.act.life != Life::Closing;
                (t.id, t.url.as_str(), allowed)
            }),
    )?;
    Ok((env.revision, resolved))
}
fn validate_run(c: &Core, r: &Run) -> Fallible<Option<Vec<Target>>> {
    let s = r.owner;
    if c.b.scope_private(s)
        || c.b
            .env(s.environment)
            .is_none_or(|e| !e.ready() || e.revision != r.revision)
    {
        return Err("原环境或线路已变化，未进入下一步".into());
    }
    if r.plan.recipe.pair
        && c.b
            .space(s.workspace)
            .is_none_or(|ws| ws.split != r.tabs || ws.stacked != r.plan.recipe.stacked)
    {
        return Err("对照布局已改变，不再调整窗口".into());
    }
    let mut outputs = Vec::with_capacity(r.tabs.len());
    for (&id, url) in r.tabs.iter().zip(&r.plan.recipe.pages) {
        let t =
            c.b.tab(id)
                .filter(|t| t.scope() == s && t.url == *url)
                .ok_or("页面已关闭、重定向或转入其他身份")?;
        if c.control.active(t.id)
            || t.act.restricted
            || t.act.controlled
            || t.act.dirty
            || t.act.non_replayable
            || t.act.life == Life::Failed
            || !t.act.error.is_empty()
            || t.act.status >= 400
        {
            return Err("页面存在未保存内容、控制授权或加载错误，请人工核对".into());
        }
        // A second background page may remain lazy until the user opens it.
        if !r.plan.recipe.pair && !outputs.is_empty() {
            outputs.push(t.target());
            continue;
        }
        if t.act.life != Life::Live || t.act.doc == 0 || t.act.loading || t.act.status == 0 {
            if r.at.elapsed() > Duration::from_secs(50) {
                return Err("没有在时限内确认页面，不自动刷新".into());
            }
            return Ok(None);
        }
        outputs.push(t.target());
    }
    Ok(Some(outputs))
}

impl Core {
    pub(super) fn lab_prepare_flows(&mut self) {
        let mut ids = HashSet::new();
        let mut schedules = HashSet::new();
        if self.lab.config.work.recipes.len() > 100
            || self.lab.config.work.recipes.iter().any(|r| {
                r.id == 0
                    || r.owner.workspace == 0
                    || r.owner.environment == 0
                    || !ids.insert(r.id)
                    || r.recipe.validate().is_err()
            })
            || self.lab.config.work.weekly.iter().any(|(s, t)| {
                !schedules.insert(*s) || t.validate().is_err() || t.interval() != WEEK
            })
        {
            self.lab.activity.config_locked = true;
            self.error(1, "工作流或定期整理配置异常，已停止执行并保留原文件");
        }
    }
    fn lab_launch_flow(&mut self, k: Key, draft: Preview) -> Fallible<Id> {
        if k != draft.key
            || draft.at.elapsed() > Duration::from_secs(120)
            || draft.generation != self.b.generation
        {
            return Err("试算已过期或窗口已变化，请再次核对".into());
        }
        let (revision, now_plan) = try_plan(self, k, &draft.plan.recipe)?;
        if revision != draft.revision || now_plan != draft.plan {
            return Err("目标、线路或标签已变化，本次没有打开页面".into());
        }
        let s = k.scope();
        let runs = &self.lab.activity.workflow.runs;
        if runs.iter().any(|r| r.owner == s && r.outcome.is_none()) {
            return Err("本项目还有一条命令链等待页面确认".into());
        }
        if runs.iter().filter(|r| r.outcome.is_none()).count() >= 4 {
            return Err("请先完成其他工作区的命令链".into());
        }
        let mut ids = Vec::with_capacity(2);
        for (url, &existing) in now_plan.recipe.pages.iter().zip(&now_plan.existing) {
            let id = if let Some(id) = existing {
                id
            } else {
                self.b
                    .open(s.workspace, url, Some(k.target.tab), false, false)?
            };
            ids.push(id);
        }
        self.b.focus_in(s.workspace, ids[0])?;
        if now_plan.recipe.pair {
            self.b
                .pair(s.workspace, ids.clone(), now_plan.recipe.stacked)?;
        }
        let id = self.ticket();
        let runs = &mut self.lab.activity.workflow.runs;
        if runs.len() >= 24
            && let Some(i) = runs.iter().rposition(|r| r.outcome.is_some())
        {
            runs.remove(i);
        }
        runs.push_front(Run {
            id,
            owner: s,
            at: Instant::now(),
            revision,
            plan: now_plan,
            tabs: ids,
            outcome: None,
            took_ms: 0,
        });
        self.changed();
        Ok(id)
    }
    pub(super) fn lab_tick_flows(&mut self, automatic: bool) {
        let state = &mut self.lab.activity.workflow;
        state.runs.retain(|r| !self.b.scope_private(r.owner));
        state.reports.retain(|(s, _), _| !self.b.scope_private(*s));
        let changes = state
            .runs
            .iter()
            .filter(|r| r.outcome.is_none())
            .map(|r| r.id)
            .collect::<Vec<_>>();
        for id in changes {
            let Some(run) = self.lab.activity.workflow.runs.iter().find(|r| r.id == id) else {
                continue;
            };
            let result = match validate_run(self, run) {
                Ok(None) => continue,
                Ok(Some(t)) => Ok(t),
                Err(e) => Err(e),
            };
            if let Some(r) = self
                .lab
                .activity
                .workflow
                .runs
                .iter_mut()
                .find(|r| r.id == id)
            {
                r.took_ms = r.at.elapsed().as_millis() as u64;
                r.outcome = Some(result);
            }
            self.repaint();
        }
        let state = &mut self.lab.activity.workflow;
        let overdue = state
            .collecting
            .iter()
            .filter(|(_, (_, t))| t.elapsed() > Duration::from_secs(60))
            .map(|(&s, &(id, _))| (s, id))
            .collect::<Vec<_>>();
        for (s, id) in overdue {
            self.lab_weekly_done(s, id, Err("本地收藏查询超时，未合并或删除记录".into()));
        }
        if !automatic {
            return;
        }
        let state = &mut self.lab.activity.workflow;
        if state
            .last
            .is_some_and(|t| t.elapsed() < Duration::from_secs(5))
        {
            return;
        }
        state.last = Some(Instant::now());
        let mut due = Vec::new();
        for (s, t) in &mut self.lab.config.work.weekly {
            if self.b.scope_private(*s)
                || self.lab.config.work.paused.contains(s)
                || state.collecting.contains_key(s)
            {
                continue;
            }
            if let Trigger::ReadOnce(_) = t.poll(now()) {
                due.push(*s);
            }
        }
        if !due.is_empty() {
            let _ = self.lab_persist();
        }
        for s in due {
            if let Err(e) = self.lab_collect_weekly(s) {
                self.error(self.b.space(s.workspace).map_or(0, |w| w.window), e);
            }
        }
    }
    fn lab_collect_weekly(&mut self, s: Scope) -> Fallible {
        if self.shutting_down
            || self.b.scope_private(s)
            || self.lab.activity.workflow.collecting.contains_key(&s)
        {
            return Err("项目不可用或正在整理，请稍后查看".into());
        }
        let tx = self.lab.inbox.tx.clone();
        let op = self.ticket();
        self.store.run(0, op, move |db| {
            let result = (|| -> Fallible<(String, Vec<Stamp>)> {
                // Bound memory even if the user saved many large bookmarks.
                let rows = db
                    .search(s, Some(RecordKind::Bookmark), "", 501)
                    .map_err(err)?;
                let complete = rows.len() <= 500;
                let mut stamps = Vec::new();
                let input = rows
                    .iter()
                    .take(500)
                    .filter(|r| {
                        r.scope == s
                            && !r.private
                            && !r.excluded
                            && r.kind == RecordKind::Bookmark
                            && matches!(db.site_excluded(s, &r.url), Ok(false))
                    })
                    .map(|r| {
                        stamps.push(memory::pin(r));
                        (r.id, r.url.as_str(), r.updated_ms.max(0) as u64)
                    });
                let text = weekly(input, now(), complete);
                Ok((text, stamps))
            })();
            let _ = tx.send(Mail::Weekly(s, op, result));
            Ok(Update::Lab(serde_json::Value::Null))
        })?;
        self.lab
            .activity
            .workflow
            .collecting
            .insert(s, (op, Instant::now()));
        Ok(())
    }
    pub(in crate::lab) fn lab_weekly_done(
        &mut self,
        s: Scope,
        id: Id,
        outcome: Fallible<(String, Vec<Stamp>)>,
    ) {
        let state = &mut self.lab.activity.workflow;
        if !state.collecting.get(&s).is_some_and(|(op, _)| *op == id) {
            return;
        }
        state.collecting.remove(&s);
        if self.b.scope_private(s) {
            return;
        }
        let stale = outcome.is_err()
            || self
                .lab
                .source_barrier
                .get(&s)
                .is_some_and(|&barrier| barrier >= id);
        let (body, stamps) = if stale {
            (
                outcome
                    .err()
                    .unwrap_or_else(|| "资料已变化，请再做一次本地整理".into()),
                Vec::new(),
            )
        } else {
            outcome.unwrap_or_default()
        };
        state.reports.insert(
            (s, true),
            Report {
                id,
                title: "每周收藏整理".into(),
                body,
                stale,
                stamps,
            },
        );
        self.repaint();
    }
    pub(in crate::lab) fn lab_invalidate_flow(&mut self, s: Scope) {
        self.lab
            .activity
            .workflow
            .reports
            .retain(|(owner, _), _| *owner != s);
        self.lab.activity.workflow.collecting.remove(&s);
    }
    fn lab_release_review(&mut self, s: Scope) {
        use std::fmt::Write;
        let mut text = String::from(
            "# 项目发布前检查\n\n仅核对本机浏览现场。没有上传、提交、修改页面或对外发送。\n",
        );
        let mut pages = 0;
        let mut alerts = 0;
        for t in self
            .b
            .in_space(s.workspace)
            .filter(|t| t.scope() == s && !t.internal() && !t.act.restricted)
        {
            pages += 1;
            let mut flags = vec![];
            if t.act.dirty {
                flags.push("未保存输入")
            }
            if t.act.transferring || t.act.loading {
                flags.push("正在传输或加载")
            }
            if !t.act.error.is_empty() || t.act.status >= 400 {
                flags.push("页面错误")
            }
            if t.act.status == 0 {
                flags.push("缺少响应状态")
            }
            if t.act.controlled || self.control.active(t.id) {
                flags.push("控制授权仍有效")
            }
            if !flags.is_empty() {
                alerts += 1;
                let _ = writeln!(text, "\n- 标签 {} · {}", t.id, flags.join("、"));
            }
        }
        let research = self
            .lab
            .history
            .iter()
            .filter(|r| r.key.scope() == s && (concern(r) || !r.finished))
            .count();
        let unverified = self
            .lab
            .history
            .iter()
            .filter(|r| r.key.scope() == s)
            .map(|r| {
                r.study
                    .columns()
                    .iter()
                    .enumerate()
                    .map(|(i, _)| {
                        r.study
                            .citation_index(i)
                            .iter()
                            .enumerate()
                            .filter(|(j, _)| {
                                r.verdicts
                                    .get(&(i, *j))
                                    .is_none_or(|v| *v == zhi_intelligence::Verdict::Unverified)
                            })
                            .count()
                    })
                    .sum::<usize>()
            })
            .sum::<usize>();
        let (active, need, _) = self.transfers.summary(s);
        let _ = write!(
            text,
            "\n检查 {pages} 页，{alerts} 页需复核。\n\n- 研究待核对 {research} 轮\n- 尚未标注的引文 {unverified} 处\n- 下载进行中 {active} 项，待处理 {need} 项\n\n请单独核验版本、授权、发布材料和收件人。此检查不会认定可以发布。"
        );
        let id = self.ticket();
        self.lab.activity.workflow.reports.insert(
            (s, false),
            Report {
                id,
                title: "项目发布前检查".into(),
                body: text,
                stale: false,
                stamps: Vec::new(),
            },
        );
    }
}

fn next_tool(follow: Follow) -> Option<Tool> {
    Some(match follow {
        Follow::Note => Tool::Note,
        Follow::Reader => Tool::Read,
        Follow::Research => Tool::Ai,
        Follow::Translation => Tool::Translate,
        Follow::Agent => Tool::Agent,
        Follow::Scripts => Tool::Scripts,
        Follow::Monitor => Tool::Tasks,
        Follow::None => return None,
    })
}
fn run_card(m: &mut Panel, r: &Run) {
    let status = match &r.outcome {
        None => "等待页面",
        Some(Ok(_)) => "已就绪",
        Some(Err(_)) => "待核对",
    };
    m.button(
        "›",
        short(&r.plan.recipe.name, 30),
        status,
        cmd(A::Go(Section::ChainStatus(r.id))),
    );
}
pub(super) fn tasks(c: &Core, s: Scope, m: &mut Panel, filter: u8) -> usize {
    let state = &c.lab.activity.workflow;
    let mut count = 0;
    for r in state.runs.iter().filter(|r| r.owner == s) {
        let category = match &r.outcome {
            None => 2,
            Some(Ok(_)) => 3,
            Some(Err(_)) => 1,
        };
        if filter == category {
            run_card(m, r);
            count += 1;
        }
    }
    for (&(owner, is_weekly), r) in &state.reports {
        if owner == s && filter == (if r.stale { 1 } else { 3 }) {
            m.button(
                "文",
                &r.title,
                if r.stale { "待核对" } else { "本机草稿" },
                flow(E::Report(is_weekly)),
            );
            count += 1;
        }
    }
    if filter == 2 && state.collecting.contains_key(&s) {
        m.status("正在本机整理收藏", Tone::Subtle);
        count += 1;
    }
    count
}
impl Shell {
    fn lab_flow_form(&mut self, r: Recipe, w: &mut Window, cx: &mut Cx) {
        self.set(Field::Lab(35), &r.name, w, cx);
        self.set(
            Field::Lab(36),
            r.pages.first().map_or("", String::as_str),
            w,
            cx,
        );
        self.set(
            Field::Lab(37),
            r.pages.get(1).map_or("", String::as_str),
            w,
            cx,
        );
        self.lab_ui.task_ui.workflow = Form {
            pair: r.pair,
            stacked: r.stacked,
            follow: Some(r.follow),
            trial: None,
        };
        self.lab_go(Section::ChainEdit);
    }
    fn lab_flow_trial(&mut self, c: &mut Core, k: Key, recipe: Recipe) -> Fallible {
        let (revision, plan) = try_plan(c, k, &recipe)?;
        self.lab_ui.task_ui.workflow.trial = Some(Preview {
            nonce: c.ticket(),
            key: k,
            at: Instant::now(),
            revision,
            generation: c.b.generation,
            plan,
        });
        self.lab_go(Section::ChainTrial);
        Ok(())
    }
    pub(super) fn lab_edit_flow(
        &mut self,
        c: &mut Core,
        k: Key,
        e: E,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let s = k.scope();
        match e {
            E::Start => {
                // No vendor or destination is pre-authorized. Reuse at most
                // two stable addresses the user already opened in this scope.
                let mut urls = Vec::new();
                let first = c.b.resolve(k.target).ok();
                for t in first.into_iter().chain(c.b.in_space(s.workspace)) {
                    if t.scope() != s
                        || !t.durable()
                        || t.act.restricted
                        || t.act.controlled
                        || t.act.dirty
                        || urls.contains(&t.url)
                        || Recipe::new("开始工作", &t.url, "", false, false, Follow::Note).is_err()
                    {
                        continue;
                    }
                    urls.push(t.url.clone());
                    if urls.len() == 2 {
                        break;
                    }
                }
                self.lab_flow_form(
                    Recipe {
                        name: "开始工作".into(),
                        pair: urls.len() == 2,
                        stacked: false,
                        pages: urls,
                        follow: Follow::Note,
                    },
                    w,
                    cx,
                );
            }
            E::FromObservation(request) => {
                let audit = c
                    .hub
                    .audit()
                    .into_iter()
                    .find(|r| r.request == request && r.target == k.target)
                    .ok_or("找不到对应的受控查看记录")?;
                let recipe = Recipe::observed(&audit, k.target, &c.b.resolve(k.target)?.url)?;
                self.lab_flow_form(recipe, w, cx);
                c.lab.msg(
                    k,
                    "只取可重访的网址。输入、账号、页面内容和 Agent 授权均不继承",
                    Tone::Subtle,
                );
            }
            E::Pair => self.lab_ui.task_ui.workflow.pair ^= true,
            E::Stack => self.lab_ui.task_ui.workflow.stacked ^= true,
            E::Follow(v) => self.lab_ui.task_ui.workflow.follow = Some(v),
            E::Trial => {
                let form = &self.lab_ui.task_ui.workflow;
                let recipe = Recipe::new(
                    &self.text(Field::Lab(35), cx),
                    &self.text(Field::Lab(36), cx),
                    &self.text(Field::Lab(37), cx),
                    form.pair,
                    form.stacked,
                    form.follow.unwrap_or(Follow::None),
                )?;
                self.lab_flow_trial(c, k, recipe)?;
            }
            E::Saved(id) => {
                let r = c
                    .lab
                    .config
                    .work
                    .recipes
                    .iter()
                    .find(|r| r.id == id && r.owner == s)
                    .ok_or("命令链已移除")?;
                let recipe = r.recipe.clone();
                self.lab_flow_trial(c, k, recipe)?;
            }
            E::Named(name) => {
                let r = c
                    .lab
                    .config
                    .work
                    .recipes
                    .iter()
                    .find(|r| r.owner == s && r.recipe.name == name)
                    .ok_or("本项目没有同名命令链，请先创建并试算")?;
                let recipe = r.recipe.clone();
                self.lab_flow_trial(c, k, recipe)?;
            }
            E::Save(nonce) | E::Dispatch(nonce) => {
                if self.lab_ui.section != Section::ChainTrial {
                    return Err("请先试算并核对目标".into());
                }
                let draft = self
                    .lab_ui
                    .task_ui
                    .workflow
                    .trial
                    .as_ref()
                    .filter(|v| {
                        v.nonce == nonce && v.key == k && v.at.elapsed() < Duration::from_secs(120)
                    })
                    .ok_or("试算已过期，未启动工作流")?
                    .clone();
                if e == E::Save(nonce) {
                    if c.lab.activity.config_locked {
                        return Err("设置锁定，未保存工作流".into());
                    }
                    let all = &mut c.lab.config.work.recipes;
                    if all.len() >= 100
                        || all
                            .iter()
                            .any(|r| r.owner == s && r.recipe.name == draft.plan.recipe.name)
                    {
                        return Err("同名工作流已存在或达到上限，请改名或移除旧版".into());
                    }
                    all.push(Saved {
                        id: c.b.allocate(),
                        owner: s,
                        recipe: draft.plan.recipe,
                    });
                    c.lab_persist()?;
                    c.lab.msg(k, "已加入本项目命令链，未自动执行", Tone::Good);
                } else {
                    if self.ws != s.workspace {
                        return Err("请回到原工作区执行".into());
                    }
                    self.lab_ui.task_ui.workflow.trial = None;
                    let id = c.lab_launch_flow(k, draft)?;
                    self.lab_reset(Section::Workflows);
                    self.lab_go(Section::ChainStatus(id));
                }
            }
            E::Remove(id) => {
                c.lab
                    .config
                    .work
                    .recipes
                    .retain(|r| r.owner != s || r.id != id);
                c.lab_persist()?;
                self.lab_ui.task_ui.workflow.trial = None;
                c.lab.msg(k, "已移除命令链，现有页面保留", Tone::Subtle);
            }
            E::Cancel(id) => {
                let run = c
                    .lab
                    .activity
                    .workflow
                    .runs
                    .iter_mut()
                    .find(|r| r.id == id && r.owner == s && r.outcome.is_none())
                    .ok_or("该命令链已结束")?;
                run.took_ms = run.at.elapsed().as_millis() as u64;
                run.outcome = Some(Err("已停止等待，不会继续下一步。已打开的页面保留".into()));
            }
            E::Continue(id) => {
                let run = c.lab.activity.workflow.run(s, id)?;
                let Some(Ok(targets)) = &run.outcome else {
                    return Err("请先确认页面状态".into());
                };
                let tool = next_tool(run.plan.recipe.follow).ok_or("此命令链已结束")?;
                if validate_run(c, run)?.as_ref() != Some(targets)
                    || self.ws != s.workspace
                    || c.b.current(s.workspace).map(|t| t.target()) != targets.first().copied()
                    || c.b
                        .space(s.workspace)
                        .is_none_or(|space| space.window != self.id)
                {
                    return Err("原页面、窗口或身份已变化，请回到原页重新试算".into());
                }
                let target = targets[0];
                if self
                    .dock
                    .as_ref()
                    .is_some_and(|(_, l)| l.what.tool() == Some(tool) && l.target != target)
                {
                    return Err("已停靠工具属于另一网页，请先收回它".into());
                }
                let intent = flow(E::Continue(id));
                let anchor = self.anchor(&intent);
                self.show(c, Sheet::Tool(tool), intent, anchor, 0, w, cx)?;
                if tool == Tool::Tasks && self.lab_ui.key.is_some_and(|key| key.target == target) {
                    self.lab_go(Section::Watches);
                }
            }
            E::Weekly => {
                c.lab_collect_weekly(s)?;
                self.lab_reset(Section::Workflows);
                self.lab_go(Section::FlowReport(true));
            }
            E::WeeklySchedule(on) => {
                if c.lab.activity.config_locked {
                    return Err("设置锁定，未改动计划".into());
                }
                c.lab.config.work.weekly.retain(|(scope, _)| *scope != s);
                if on {
                    let mut timer = Schedule::new(WEEK, now(), Risk::Read)?;
                    timer.enabled = true;
                    c.lab.config.work.weekly.push((s, timer));
                }
                c.lab_persist()?;
            }
            E::Release => {
                c.lab_release_review(s);
                self.lab_go(Section::FlowReport(false));
            }
            E::Report(weekly) => self.lab_go(Section::FlowReport(weekly)),
            E::SaveReport(id, weekly) => {
                let report = c
                    .lab
                    .activity
                    .workflow
                    .reports
                    .get(&(s, weekly))
                    .filter(|r| r.id == id && !r.stale)
                    .ok_or("本地报告已变化，请重新核对")?;
                if c.lab
                    .storage
                    .values()
                    .any(|v| matches!(v,Persistence::Save(key,None)if key.scope()==s))
                {
                    return Err("上一次保存仍在等待写入结果".into());
                }
                let record = Record {
                    scope: s,
                    kind: RecordKind::Note,
                    title: report.title.clone(),
                    body: report.body.clone(),
                    tab: k.target.tab,
                    document: k.target.document,
                    ..Default::default()
                };
                let stamps = report.stamps.clone();
                local::save_record(c, k, record, None, stamps, HashSet::new())?;
            }
        }
        Ok(())
    }
}

impl Shell {
    pub(super) fn lab_flow_panel(&self, c: &Core, k: Key, page: Section, m: &mut Panel) {
        let s = k.scope();
        let state = &c.lab.activity.workflow;
        let form = &self.lab_ui.task_ui.workflow;
        m.title = "工作流".into();
        match page {
            Section::Workflows => {
                m.section("常用模板");
                m.button("›", "开始工作", "试算开页与对照", flow(E::Start));
                m.button("›", "一键阅读", "打开阅读", Intent::Tool(Tool::Read));
                m.button("›", "批量整理资料", "勾选页面", action(L::Organize));
                m.button(
                    "›",
                    "每日更新检查",
                    "本机对比",
                    action(L::Watch(watch::Edit::New(1440))),
                );
                m.button("›", "每周收藏整理", "仅列建议", flow(E::Weekly));
                m.button("›", "项目发布前检查", "本机报告", flow(E::Release));
                m.button(
                    "›",
                    "网站更新监控",
                    "关注范围",
                    action(L::Watch(watch::Edit::Open)),
                );
                if c.lab.drafts.get(&k).is_some_and(|d| !d.papers.is_empty()) {
                    m.key("保存所选资料为笔记", action(L::Save));
                }
                m.section("本项目的命令链");
                if c.lab.config.work.paused.contains(&s) {
                    m.explain(
                        "此项目的定期任务和规则已暂停。恢复前请核对已启用项目。",
                        Tone::Warn,
                    );
                    m.key("查看个人规则", cmd(A::Go(Section::Rules)));
                }
                for r in c.lab.config.work.recipes.iter().filter(|r| r.owner == s) {
                    m.button("›", &r.recipe.name, "试算", flow(E::Saved(r.id)));
                    m.key("移除此命令链", flow(E::Remove(r.id)));
                }
                m.key("新增命令链", flow(E::Start));
                if let Ok(t) = c.b.resolve(k.target)
                    && let Some(event) = c
                        .hub
                        .audit()
                        .into_iter()
                        .rev()
                        .find(|event| Recipe::observed(event, k.target, &t.url).is_ok())
                {
                    m.key(
                        "从本页已完成的 Agent 查看生成草稿",
                        flow(E::FromObservation(event.request)),
                    );
                }
                m.section("可选的每周检查");
                m.explain("每七天核对本项目最新的 500 条本机收藏。错过多次只补查一次。仅显示临时建议，不打开链接或改动收藏。",Tone::Subtle);
                let schedule = c
                    .lab
                    .config
                    .work
                    .weekly
                    .iter()
                    .find(|(owner, _)| *owner == s)
                    .map(|(_, t)| t);
                let enabled = schedule.is_some_and(|t| t.enabled);
                m.toggle(
                    "允许每周检查本机收藏",
                    enabled,
                    flow(E::WeeklySchedule(!enabled)),
                );
                if let Some(t) = schedule {
                    m.label(format!("合并跳过 {} 次", t.skip_count));
                }
                m.key("任务中心", cmd(A::Go(Section::Tasks)));
            }
            Section::ChainEdit => {
                m.section("工作流名称");
                m.input(Field::Lab(35));
                m.section("可重访的网址");
                m.explain(
                    "使用项目中已打开的同址页面。最多新开两页，不保存账号字段、参数或一次性链接。",
                    Tone::Subtle,
                );
                m.input(Field::Lab(36));
                m.input(Field::Lab(37));
                m.toggle("两页对照", form.pair, flow(E::Pair));
                if form.pair {
                    m.toggle("上下排列", form.stacked, flow(E::Stack));
                }
                m.section("页面就绪后");
                m.chips(
                    Follow::ALL
                        .iter()
                        .map(|&v| (v.label().into(), flow(E::Follow(v)), form.follow == Some(v)))
                        .collect(),
                    2,
                );
                m.explain(
                    "后续工具仍由你打开。模型发送、脚本与 Agent 不继承授权。",
                    Tone::Subtle,
                );
                m.action("只读试算", flow(E::Trial));
            }
            Section::ChainTrial => {
                let Some(d) = form.trial.as_ref().filter(|v| v.key == k) else {
                    m.status("本次试算已结束", Tone::Subtle);
                    return;
                };
                let p = &d.plan;
                m.section(format!("试算  ·  {}", p.recipe.name));
                for (i, (url, existing)) in p.recipe.pages.iter().zip(&p.existing).enumerate() {
                    m.label(format!(
                        "第 {} 页  ·  {}",
                        i + 1,
                        existing
                            .map_or("新开普通标签".into(), |v| format!("使用现有标签 {v}"))
                    ));
                    m.paragraph(url);
                }
                if p.recipe.pair {
                    m.label(if p.recipe.stacked {
                        "两页上下对照"
                    } else {
                        "两页左右对照"
                    });
                }
                m.label(format!("后续工具  ·  {}", p.recipe.follow.label()));
                m.explain("试算期间没有联网。启动后按本项目的身份和线路访问已列网址。如页面重定向或加载失败，将停止后续步骤，不会自动重试。",Tone::Warn);
                if !c
                    .lab
                    .config
                    .work
                    .recipes
                    .iter()
                    .any(|r| r.owner == s && r.recipe.name == p.recipe.name)
                {
                    m.key("保存为可重复工作流", flow(E::Save(d.nonce)));
                }
                m.keys([
                    control("取消", A::Back, false),
                    ("执行一次", flow(E::Dispatch(d.nonce)), true),
                ]);
            }
            Section::ChainStatus(id) => {
                let Ok(r) = state.run(s, id) else {
                    m.status("工作流已离开暂存", Tone::Subtle);
                    return;
                };
                m.section(&r.plan.recipe.name);
                for (index, tab) in r.tabs.iter().enumerate() {
                    m.label(format!(
                        "{}标签 {tab}",
                        if r.plan.existing[index].is_some() {
                            "复用"
                        } else {
                            "新建"
                        }
                    ));
                    m.paragraph(&r.plan.recipe.pages[index]);
                }
                if r.outcome.is_some() {
                    m.label(format!("耗时 {} 毫秒", r.took_ms));
                }
                match &r.outcome {
                    Some(Ok(_)) => {
                        m.status("页面和布局已核对", Tone::Good);
                        if r.tabs.len() > 1 && !r.plan.recipe.pair {
                            m.label("后一页保持后台标签，内容在打开时加载");
                        }
                        if r.plan.recipe.follow != Follow::None {
                            m.key(
                                &format!("打开{}", r.plan.recipe.follow.label()),
                                flow(E::Continue(id)),
                            );
                        }
                    }
                    Some(Err(e)) => m.explain(e, Tone::Warn),
                    None => {
                        m.status(
                            format!("正在等待网页 · {} 秒", r.at.elapsed().as_secs()),
                            Tone::Subtle,
                        );
                        m.key("停止等待，保留已打开的页面", flow(E::Cancel(id)));
                    }
                }
                m.key("任务中心", cmd(A::Go(Section::Tasks)));
            }
            Section::FlowReport(weekly) => {
                if weekly && state.collecting.contains_key(&s) {
                    m.status("正在核对本机记录", Tone::Subtle);
                    return;
                }
                let Some(r) = state.reports.get(&(s, weekly)) else {
                    m.status("报告已失效，请重新检查", Tone::Warn);
                    return;
                };
                m.section(&r.title);
                if r.stale {
                    m.explain(&r.body, Tone::Warn);
                } else {
                    compose::pages(m, &r.body, self.lab_ui.output_page, |n| {
                        cmd(A::Result(output::OutputAction::Page(n)))
                    });
                    m.key("保存本地笔记", flow(E::SaveReport(r.id, weekly)));
                }
                m.key(
                    "再次检查",
                    flow(if weekly { E::Weekly } else { E::Release }),
                );
                if weekly {
                    m.tool(Tool::Bookmarks);
                }
                m.key("返回工作流", cmd(A::Go(Section::Workflows)));
            }
            _ => {}
        }
    }
}
