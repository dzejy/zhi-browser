use super::*;
use crate::{
    model::{Life, Tier},
    navigation,
    prefs::Layout,
};
use std::sync::OnceLock;
use zhi_engine::Command;
use zhi_intelligence::rules::{self as engine, Decision, Kind as K, Trigger};
#[derive(Default)]
pub(super) struct State {
    undo: HashMap<Scope, Vec<Vec<Rule>>>,
    recent: VecDeque<(Scope, u64, String, String, Tone)>,
    effects: VecDeque<(Target, Effect)>,
    reading: HashMap<Target, String>,
    pending: HashMap<Id, Pending>,
    entered: Option<Id>,
    idle: Option<Instant>,
}
enum Effect {
    Zoom(u32, u32),
    Pin(Tier, String, String),
    Layout(Box<Option<Layout>>, Box<Layout>),
}
struct Pending {
    target: Target,
    started: Instant,
    rule: Rule,
}
impl State {
    pub(super) fn restrict(&mut self, tab: Id) {
        self.pending.retain(|_, p| p.target.tab != tab);
        self.reading.retain(|t, _| t.tab != tab);
    }
    pub(super) fn pause(&mut self) {
        // The page may already have processed a command. Its document
        // remains in seen, so unlock never reissues a pending action.
        self.pending.clear();
    }
    pub(super) fn workspace_removed(&mut self, id: Id) {
        if self.entered == Some(id) {
            self.entered = None;
        }
        self.pending.retain(|_, v| v.target.workspace != id);
        self.reading.retain(|t, _| t.workspace != id);
        self.recent.retain(|(s, ..)| s.workspace != id);
        self.effects.retain(|(t, _)| t.workspace != id);
        self.undo.retain(|s, _| s.workspace != id);
    }
    pub(super) fn pending_count(&self) -> usize {
        self.pending.len()
    }
}
#[derive(Default)]
pub(super) struct Form {
    editing: Option<Rule>,
    kind: Option<K>,
    enabled: bool,
    preview: Option<Arc<OnceLock<Fallible<Vec<Rule>>>>>,
    page: usize,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RuleAction {
    New,
    Edit(String),
    Kind(K),
    Flip,
    Enable(bool, String),
    Save,
    Remove,
    Undo,
    Restore,
    Import,
    ConfirmImport,
    Copy,
    Read(usize),
    ThisPage,
}
use RuleAction as E;
fn edit(e: E) -> Intent {
    action(L::Rule(e))
}
fn host(c: &Core, t: Target) -> Fallible<String> {
    let tab = c.b.resolve(t)?;
    if tab.internal()
        || tab.transient.is_some()
        || c.control.active(tab.id)
        || c.b.scope_private(tab.scope())
        || tab.act.non_replayable
        || tab.act.restricted
        || tab.act.controlled
    {
        return Err("普通网页就绪且已归还控制后才能应用".into());
    }
    let site = navigation::host(&tab.url);
    if site.is_empty() {
        Err("缺少网站域名".into())
    } else {
        Ok(site)
    }
}
fn entry(c: &Core, s: Scope) -> &[Rule] {
    c.lab
        .config
        .work
        .books
        .iter()
        .find_map(|(scope, b)| (*scope == s).then_some(b.as_slice()))
        .unwrap_or(&[])
}
fn book(c: &mut Core, s: Scope) -> &mut Vec<Rule> {
    let list = &mut c.lab.config.work.books;
    let i = list
        .iter()
        .position(|(scope, _)| *scope == s)
        .unwrap_or_else(|| {
            list.push((s, vec![]));
            list.len() - 1
        });
    &mut list[i].1
}
fn store(c: &mut Core, s: Scope, items: Vec<Rule>, undo: bool) -> Fallible {
    if c.lab.activity.config_locked || c.b.scope_private(s) {
        return Err("该项目或规则设置无法写入".into());
    }
    let accepted = engine::validate_book(&items)?;
    if accepted == entry(c, s) {
        return Ok(());
    }
    let previous = std::mem::replace(book(c, s), accepted);
    // Editing or importing a preference must not mutate pages that were
    // already open. A new document or explicit "apply to this page" can.
    c.lab.activity.seen.extend(
        c.b.in_space(s.workspace)
            .filter(|tab| tab.scope() == s && tab.act.doc != 0)
            .map(|tab| tab.target()),
    );
    if s.workspace == c.b.active {
        c.lab.activity.rules.entered = Some(s.workspace);
    }
    if !undo {
        let list = c.lab.activity.rules.undo.entry(s).or_default();
        list.push(previous);
        if list.len() > 16 {
            list.remove(0);
        }
    }
    c.lab_persist()
}
fn pick<'a>(c: &'a Core, s: Scope, event: Trigger<'_>) -> Vec<&'a Rule> {
    let list = entry(c, s);
    engine::trial(
        list,
        event,
        c.lab.config.work.paused.contains(&s),
        c.b.scope_private(s),
    )
    .into_iter()
    .filter(|h| h.decision == Decision::Ready)
    .map(|h| &list[h.index])
    .collect()
}
fn ready(c: &Core, t: Target) -> bool {
    c.b.resolve(t).is_ok_and(|tab| {
        tab.act.life == Life::Live
            && tab.transient.is_none()
            && !c.control.active(tab.id)
            && tab.act.doc != 0
            && !tab.act.loading
            && tab.act.error.is_empty()
            && !tab.act.controlled
            && !tab.act.restricted
            && !tab.act.non_replayable
            && !tab.internal()
    }) && !c.b.scope_private(scope(t))
        && c.b.env(t.environment).is_some_and(|e| e.ready())
}
impl Core {
    /// The migration UI submits only the checked, explicitly confirmed
    /// rulebook. Execution rights and previous identifiers never transfer.
    pub fn lab_import_rules(&mut self, s: Scope, raw: &str) -> Fallible<usize> {
        self.lab_init();
        let incoming = engine::import(raw)?;
        self.lab_merge_rules(s, &incoming)
    }
    fn lab_merge_rules(&mut self, s: Scope, incoming: &[Rule]) -> Fallible<usize> {
        if !self.life.interactive()
            || self.lab.activity.config_locked
            || self.b.scope_private(s)
            || self.b.space(s.workspace).is_none()
            || self.b.env(s.environment).is_none()
        {
            return Err("当前项目或规则已失效，未导入".into());
        }
        if incoming.is_empty() {
            return Err("没有可导入的规则".into());
        }
        let mut rules = entry(self, s).to_vec();
        let previous = rules.len();
        for mut r in engine::validate_book(incoming)? {
            // Match the action even when a previous import re-keyed the
            // rule or a user has since edited its label, priority or status.
            if rules.iter().any(|prior| {
                prior.kind == r.kind && prior.pattern == r.pattern && prior.value == r.value
            }) {
                continue;
            }
            if rules.len() == 256 {
                return Err("合并后超过 256 条限制，未导入".into());
            }
            r.id = format!("zhi-{}", self.b.allocate());
            r.enabled = false;
            rules.push(r);
        }
        let count = rules.len() - previous;
        if count != 0 {
            store(self, s, rules, false)?;
        }
        Ok(count)
    }
    pub fn lab_download_rule(&self, s: Scope, extension: &str) -> (Option<String>, Option<String>) {
        if self.lab.activity.config_locked || self.b.scope_private(s) || !self.life.automatic() {
            return (None, None);
        }
        let list = pick(self, s, Trigger::Download(extension));
        let get = |kind: K| {
            list.iter()
                .find(|r| r.kind == kind)
                .map(|r| r.value.clone())
        };
        (get(K::Folder), get(K::Completed))
    }
    pub(super) fn lab_prepare_rules(&mut self) {
        let mut seen = HashSet::new();
        for (scope, rules) in &mut self.lab.config.work.books {
            if !seen.insert(*scope) || engine::validate_book(rules).is_err() {
                self.lab.activity.config_locked = true;
                self.error(1, "规则内容或所属项目异常，保留原文件并停止执行规则");
                return;
            }
            if let Ok(accepted) = engine::validate_book(rules) {
                *rules = accepted
            }
        }
    }
    fn lab_rule_log(&mut self, t: Target, r: &Rule, text: impl Into<String>, tone: Tone) {
        if self.b.scope_private(scope(t)) {
            return;
        }
        let list = &mut self.lab.activity.rules.recent;
        list.push_front((scope(t), now(), r.id.clone(), short(&text.into(), 94), tone));
        list.truncate(160);
        self.repaint();
    }
    fn lab_rule_applied(&mut self, t: Target, effect: Effect) {
        self.lab.activity.rules.effects.push_front((t, effect));
        self.lab.activity.rules.effects.truncate(48);
    }
    fn lab_restore_rule(&mut self, t: Target) -> Fallible {
        let item = self
            .lab
            .activity
            .rules
            .effects
            .iter()
            .position(|(id, _)| *id == t)
            .ok_or("此文档没有可撤销的效果")?;
        let tab = self.b.resolve(t)?;
        if tab.act.controlled
            || tab.act.restricted
            || tab.act.loading
            || self.control.active(t.tab)
            || tab.transient.is_some()
            || self.b.scope_private(tab.scope())
        {
            return Err("原页面尚未就绪".into());
        }
        if self.skin.saving()
            && self
                .lab
                .activity
                .rules
                .effects
                .get(item)
                .is_some_and(|(_, e)| matches!(e, Effect::Layout(..)))
        {
            return Err("显示配置正在写入，请稍后再撤销布局".into());
        }
        let mismatch = "效果又被手动调整，已保留现值";
        let (_, effect) = self
            .lab
            .activity
            .rules
            .effects
            .remove(item)
            .ok_or("效果已撤销")?;
        match effect {
            Effect::Zoom(old, new) => {
                if tab.act.zoom != new {
                    return Err(mismatch.into());
                }
                self.host.send(Command::Zoom {
                    tab: t.tab,
                    percent: old,
                })?;
                if let Some(tab) = self.b.tab_mut(t.tab) {
                    tab.act.zoom = old;
                }
            }
            Effect::Pin(tier, start, applied) => {
                if tab.tier != Tier::Pinned || tab.start != applied {
                    return Err(mismatch.into());
                }
                if let Some(tab) = self.b.tab_mut(t.tab) {
                    tab.tier = tier;
                    tab.start = start;
                }
            }
            Effect::Layout(old, current) => {
                let ws = self.b.space_mut(t.workspace).ok_or("工作区已关闭")?;
                if ws.layout.as_ref() != Some(current.as_ref()) {
                    return Err(mismatch.into());
                }
                ws.layout = *old;
            }
        }
        self.changed();
        Ok(())
    }
    fn lab_rule_queue(&mut self, t: Target, r: &Rule, a: PageAction) -> Fallible {
        if !ready(self, t) {
            return Err("原文档或线路未就绪".into());
        }
        let id = self.ticket();
        self.page(self.window_for(t.tab), t, a, Purpose::Lab(id), 0)?;
        self.lab.activity.rules.pending.insert(
            id,
            Pending {
                target: t,
                started: Instant::now(),
                rule: r.clone(),
            },
        );
        Ok(())
    }
    pub(super) fn lab_rule_reply(
        &mut self,
        id: Id,
        t: Target,
        result: Fallible<serde_json::Value>,
    ) {
        let Some(p) = self.lab.activity.rules.pending.remove(&id) else {
            return;
        };
        if p.target != t
            || !ready(self, t)
            || self.lab.config.work.paused.contains(&scope(t))
            || !entry(self, scope(t)).iter().any(|r| r == &p.rule)
        {
            return;
        }
        let r = &p.rule;
        let result = result.and_then(|v| {
            if r.kind == K::Reader {
                let cap = Capture::from_event(scope(t), t.tab, t.document, &v).map_err(err)?;
                if cap.text.trim().is_empty() {
                    return Err("原页面没有可读正文".into());
                }
                let list = &mut self.lab.activity.rules.reading;
                if list.len() >= 16
                    && let Some(first) = list.keys().next().copied()
                {
                    list.remove(&first);
                }
                list.insert(t, clipped(&cap.text, 250_000).into());
                Ok("本页正文已就绪，仅保留在当前文档")
            } else if v["ok"] == true {
                Ok("媒体已返回确认")
            } else {
                Err("没有收到页面执行确认".into())
            }
        });
        match result {
            Ok(text) => self.lab_rule_log(t, r, text, Tone::Good),
            Err(e) => self.lab_rule_log(t, r, e, Tone::Warn),
        }
    }
    fn lab_apply_rule(&mut self, t: Target, r: &Rule, list: &[Rule]) -> Fallible<&'static str> {
        let tab = self.b.resolve(t)?;
        if tab.act.controlled
            || tab.act.restricted
            || self.control.active(tab.id)
            || tab.transient.is_some()
            || self.b.scope_private(tab.scope())
        {
            return Err("协作中、临时或无痕的页面跳过此动作".into());
        }
        match r.kind {
            K::Workspace => {
                if self.skin.saving() {
                    return Err("显示配置正在写入，未切换此工作区的布局".into());
                }
                let layout = self
                    .b
                    .prefs
                    .layouts
                    .iter()
                    .find(|v| v.name == r.value)
                    .cloned()
                    .ok_or("原布局已删除或改名")?;
                let ws = self.b.space_mut(t.workspace).ok_or("原工作区已关闭")?;
                if ws.layout.as_ref() == Some(&layout) {
                    return Ok("本工作区已使用该布局");
                }
                let old = ws.layout.replace(layout.clone());
                self.lab_rule_applied(t, Effect::Layout(Box::new(old), Box::new(layout)));
                self.changed();
                Ok("已切换此工作区的布局")
            }
            K::Zoom => {
                let old = if tab.act.zoom == 0 { 100 } else { tab.act.zoom };
                let percent = number::<u32>(&r.value, "缩放百分比")?;
                self.host.send(Command::Zoom {
                    tab: t.tab,
                    percent,
                })?;
                if let Some(tab) = self.b.tab_mut(t.tab) {
                    tab.act.zoom = percent;
                }
                self.lab_rule_applied(t, Effect::Zoom(old, percent));
                Ok("已向原标签发送缩放命令")
            }
            K::Pin => {
                if !tab.durable() {
                    return Err("此页不适合恢复，未固定".into());
                }
                if tab.tier != Tier::Today {
                    return Ok("此标签已固定或常驻");
                }
                let applied = if tab.start.is_empty() {
                    &tab.url
                } else {
                    &tab.start
                };
                let old = Effect::Pin(tab.tier, tab.start.clone(), applied.to_owned());
                if let Some(tab) = self.b.tab_mut(t.tab) {
                    tab.tier = Tier::Pinned;
                    if tab.start.is_empty() {
                        tab.start = tab.url.clone();
                    }
                }
                self.lab_rule_applied(t, old);
                self.changed();
                Ok("已固定原标签")
            }
            K::Reader => {
                self.lab_rule_queue(t, r, PageAction::Capture)?;
                Ok("已请求本页正文")
            }
            K::Volume | K::Rate => {
                if list
                    .iter()
                    .position(|v| matches!(v.kind, K::Volume | K::Rate))
                    != list.iter().position(|v| v.id == r.id)
                {
                    return Ok("与上一项媒体动作合并");
                }
                let get = |kind: K| {
                    list.iter()
                        .find(|v| v.kind == kind)
                        .and_then(|v| v.value.parse::<f64>().ok())
                };
                self.lab_rule_queue(
                    t,
                    r,
                    PageAction::Media {
                        volume: get(K::Volume).map_or(-1., |v| v / 100.),
                        rate: get(K::Rate).unwrap_or(-1.),
                    },
                )?;
                Ok("已提交媒体设置")
            }
            K::Size | K::Font | K::Hide => {
                let first = list
                    .iter()
                    .find(|v| matches!(v.kind, K::Size | K::Hide | K::Font));
                if first != Some(r) {
                    return Ok("与上一项页面样式合并");
                }
                let get = |kind: K| {
                    list.iter()
                        .find(|v| v.kind == kind)
                        .map(|v| v.value.as_str())
                };
                let hide = list
                    .iter()
                    .filter(|v| v.kind == K::Hide)
                    .map(|v| v.value.as_str())
                    .collect::<Vec<_>>()
                    .join(",");
                self.rule_look(
                    self.window_for(t.tab),
                    t,
                    get(K::Size).and_then(|v| v.parse().ok()),
                    (!hide.is_empty()).then_some(hide.as_str()),
                    get(K::Font),
                )?;
                Ok("已向原文档提交样式")
            }
            K::Idle => {
                self.sleep(t.tab)?;
                Ok("已请求安全休眠")
            }
            _ => Err("此动作请先到对应工具核对授权".into()),
        }
    }
    fn lab_apply_page(&mut self, t: Target, check_idle: bool) -> Fallible {
        if !ready(self, t) {
            return Err("请等待页面及线路就绪".into());
        }
        let name = host(self, t)?;
        let list = pick(self, scope(t), Trigger::Page(&name))
            .into_iter()
            .filter(|r| (r.kind == K::Idle) == check_idle)
            .cloned()
            .collect::<Vec<_>>();
        for rule in &list {
            if check_idle {
                let tab = self.b.resolve(t)?;
                let mins = number::<u64>(&rule.value, "闲置分钟")?;
                if now().saturating_sub(tab.last_used) < mins * 60_000
                    || self.b.safe_to_sleep(t.tab).is_err()
                    || self.lab_holds(t.tab)
                {
                    continue;
                }
            }
            match self.lab_apply_rule(t, rule, &list) {
                Ok(v) => self.lab_rule_log(t, rule, v, Tone::Subtle),
                Err(e) => self.lab_rule_log(t, rule, e, Tone::Warn),
            }
        }
        Ok(())
    }
    pub(super) fn lab_apply_rules(&mut self, automatic: bool) {
        let state = &mut self.lab.activity.rules;
        state
            .reading
            .retain(|t, _| self.b.resolve(*t).is_ok() && !self.b.scope_private(scope(*t)));
        state.effects.retain(|(t, _)| self.b.resolve(*t).is_ok());
        state.undo.retain(|s, _| !self.b.scope_private(*s));
        state.recent.retain(|(s, ..)| !self.b.scope_private(*s));
        let expired = state
            .pending
            .iter()
            .filter(|(_, p)| p.started.elapsed() > Duration::from_secs(35))
            .map(|(id, _)| *id)
            .collect::<Vec<_>>();
        for id in expired {
            if let Some(p) = self.lab.activity.rules.pending.remove(&id) {
                self.lab_rule_log(p.target, &p.rule, "未收到执行回执，未重试", Tone::Warn);
            }
        }
        if self.lab.config.work.books.is_empty() {
            return;
        }
        if !automatic {
            // Entering a workspace or opening a document during a pause is
            // not an event to replay when the user resumes the schedule.
            self.lab.activity.rules.entered = Some(self.b.active);
            self.lab
                .activity
                .seen
                .extend(self.b.tabs.iter().map(|tab| tab.target()));
            return;
        }
        if self.lab.activity.rules.entered != Some(self.b.active) {
            self.lab.activity.rules.entered = Some(self.b.active);
            if let Some(tab) = self.b.current(self.b.active)
                && let Some(ws) = self.b.space(self.b.active)
            {
                let t = tab.target();
                if let Some(rule) = pick(self, scope(t), Trigger::Workspace(&ws.name))
                    .first()
                    .copied()
                    .cloned()
                {
                    match self.lab_apply_rule(t, &rule, std::slice::from_ref(&rule)) {
                        Ok(v) => self.lab_rule_log(t, &rule, v, Tone::Good),
                        Err(e) => self.lab_rule_log(t, &rule, e, Tone::Warn),
                    }
                }
            }
        }
        let idle = self
            .lab
            .activity
            .rules
            .idle
            .is_none_or(|s| s.elapsed() >= Duration::from_secs(15));
        if idle {
            self.lab.activity.rules.idle = Some(Instant::now());
        }
        let targets = self
            .b
            .tabs
            .iter()
            .filter(|tab| {
                !self.lab.config.work.paused.contains(&tab.scope())
                    && !entry(self, tab.scope()).is_empty()
            })
            .map(|t| t.target())
            .filter(|&t| ready(self, t))
            .collect::<Vec<_>>();
        let mut started = 0;
        for t in targets {
            if self.lab.activity.seen.insert(t) {
                let _ = self.lab_apply_page(t, false);
                started += 1;
                if started >= 4 {
                    break;
                }
            } else if idle {
                let _ = self.lab_apply_page(t, true);
            }
        }
    }
}

fn trial(m: &mut Panel, items: &[Rule], trigger: Trigger<'_>, paused: bool) {
    let hits = engine::trial(items, trigger, paused, false);
    if hits.is_empty() {
        m.label("无匹配规则");
        return;
    }
    for hit in hits {
        let r = &items[hit.index];
        let manual = hit.decision == Decision::Manual;
        let (state, tone) = match hit.decision {
            Decision::Paused => ("项目已暂停".into(), Tone::Subtle),
            Decision::Disabled => ("尚未启用".into(), Tone::Subtle),
            Decision::Conflict(id) => {
                let name = items
                    .iter()
                    .find(|v| v.id == id)
                    .map_or("其他规则", |v| v.name.as_str());
                (format!("已让位给 {name}"), Tone::Warn)
            }
            Decision::Ready => ("符合自动执行条件".into(), Tone::Good),
            Decision::Manual => ("需要人工授权或操作".into(), Tone::Accent),
        };
        m.status(format!("{} · {}", r.name, state), tone);
        m.explain(
            format!(
                "条件 {}，优先级 {}，{} {}",
                r.pattern,
                r.priority,
                r.kind.title(),
                r.value
            ),
            Tone::Subtle,
        );
        if manual && r.kind.needs_confirmation() && r.enabled {
            match r.kind {
                K::Translate => m.tool(Tool::Translate),
                K::Script => m.tool(Tool::Scripts),
                K::Route => m.tool(Tool::Proxy),
                K::Fullscreen => m.tool(Tool::Media),
                K::External => m.tool(Tool::Windows),
                K::Chain => m.key(
                    "试算指定命令链",
                    workflow::flow(workflow::Edit::Named(r.value.clone())),
                ),
                _ => m.key("查看工作流", cmd(A::Go(Section::Workflows))),
            }
        }
    }
}
impl Shell {
    fn lab_rule_form(
        &mut self,
        c: &Core,
        k: Key,
        editing: Option<Rule>,
        kind: K,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        let scope_name =
            c.b.space(k.target.workspace)
                .map_or("", |v| v.name.as_str());
        let site = host(c, k.target).unwrap_or_default();
        let pattern = match kind {
            K::Workspace => scope_name,
            K::Folder | K::Completed => "zip,pdf",
            _ => &site,
        };
        let name = editing.as_ref().map_or(kind.title(), |r| r.name.as_str());
        let value = editing
            .as_ref()
            .filter(|r| r.kind == kind)
            .map_or(kind.seed(), |r| r.value.as_str());
        let filter = editing
            .as_ref()
            .filter(|r| r.kind == kind)
            .map_or(pattern, |r| &r.pattern);
        self.set(Field::Lab(23), name, w, cx);
        self.set(Field::Lab(2), filter, w, cx);
        self.set(Field::Lab(3), value, w, cx);
        self.set(
            Field::Lab(4),
            editing.as_ref().map_or(0, |r| r.priority).to_string(),
            w,
            cx,
        );
        let enabled = editing
            .as_ref()
            .is_some_and(|r| r.enabled && r.kind == kind);
        self.lab_ui.task_ui.rule = Form {
            kind: Some(kind),
            enabled,
            editing,
            ..Form::default()
        };
        self.lab_go(Section::RuleEdit);
    }
    pub(super) fn lab_edit_rule(
        &mut self,
        c: &mut Core,
        k: Key,
        e: E,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let s = k.scope();
        let mut list = entry(c, s).to_vec();
        match e {
            E::New => self.lab_rule_form(c, k, None, K::Zoom, w, cx),
            E::Edit(id) => {
                let r = list.into_iter().find(|v| v.id == id).ok_or("规则已移除")?;
                let kind = r.kind;
                self.lab_rule_form(c, k, Some(r), kind, w, cx);
            }
            E::Kind(kind) => {
                let editing = self.lab_ui.task_ui.rule.editing.clone();
                self.lab_rule_form(c, k, editing, kind, w, cx);
            }
            E::Flip => self.lab_ui.task_ui.rule.enabled ^= true,
            E::Enable(enabled, id) => {
                let r = list.iter_mut().find(|v| v.id == id).ok_or("规则已移除")?;
                r.enabled = enabled;
                store(c, s, list, false)?;
                c.lab
                    .msg(k, "规则已更新，下次进入时生效。可先试算本页", Tone::Good);
            }
            E::Save | E::Remove => {
                let form = &self.lab_ui.task_ui.rule;
                let old = if let Some(old) = &form.editing {
                    Some(
                        list.iter()
                            .position(|v| v == old)
                            .ok_or("此规则已改变，请重新编辑")?,
                    )
                } else {
                    None
                };
                if e == E::Remove {
                    let i = old.ok_or("未保存的草稿不需要删除")?;
                    list.remove(i);
                } else {
                    let id = old
                        .map_or_else(|| format!("zhi-{}", c.b.allocate()), |i| list[i].id.clone());
                    let rule = Rule {
                        id,
                        name: self.text(Field::Lab(23), cx),
                        priority: number(&self.text(Field::Lab(4), cx), "规则优先级")?,
                        kind: form.kind.ok_or("请选择规则类型")?,
                        pattern: self.text(Field::Lab(2), cx),
                        value: self.text(Field::Lab(3), cx),
                        enabled: form.enabled,
                    }
                    .validated()?;
                    if let Some(i) = old {
                        list[i] = rule;
                    } else {
                        list.push(rule);
                    }
                }
                store(c, s, list, false)?;
                self.lab_back(c, w, cx);
                c.lab.msg(k, "已更新个人规则，可撤销本次更改", Tone::Good);
            }
            E::Undo => {
                let old = c
                    .lab
                    .activity
                    .rules
                    .undo
                    .get_mut(&s)
                    .and_then(Vec::pop)
                    .ok_or("没有可撤销的规则更改")?;
                store(c, s, old, true)?;
                c.lab.msg(
                    k,
                    "已还原上一次规则设置，已发生的操作请单独核对",
                    Tone::Good,
                );
            }
            E::Restore => {
                c.lab_restore_rule(k.target)?;
                c.lab
                    .msg(k, "已撤销最近一次缩放、固定或布局操作", Tone::Good);
            }
            E::Import => {
                if self
                    .lab_ui
                    .task_ui
                    .rule
                    .preview
                    .as_ref()
                    .is_some_and(|p| p.get().is_none())
                {
                    return Err("仍在读取上一份规则".into());
                }
                let path = PathBuf::from(self.text(Field::Lab(13), cx).trim().trim_matches('"'));
                if path.as_os_str().is_empty() {
                    return Err("请先选择本机规则文件".into());
                }
                // The result belongs only to this form, not the next window,
                // profile, import or editor that happens to be visible.
                let preview = Arc::new(OnceLock::new());
                self.lab_ui.task_ui.rule.preview = Some(preview.clone());
                let tx = c.lab.inbox.tx.clone();
                c.tasks.spawn(async move {
                    let value = tokio::task::spawn_blocking(move || -> Fallible<Vec<Rule>> {
                        let data = pictures::local_file(&path, &["json"], 1024 * 1024)?;
                        let source =
                            std::str::from_utf8(&data).map_err(|_| "请选择 UTF-8 规则文件")?;
                        let items = engine::import(source)?;
                        if items.is_empty() {
                            return Err("没有可导入的规则".into());
                        }
                        Ok(items)
                    })
                    .await
                    .unwrap_or_else(|_| Err("读取中断，请重新选择规则文件".into()));
                    let _ = preview.set(value);
                    let _ = tx.send(Mail::RuleReady);
                });
                self.set(Field::Lab(13), "", w, cx);
                self.lab_go(Section::RuleImport);
            }
            E::ConfirmImport => {
                if self.lab_ui.section != Section::RuleImport {
                    return Err("请先打开规则预览".into());
                }
                let preview = self
                    .lab_ui
                    .task_ui
                    .rule
                    .preview
                    .as_ref()
                    .and_then(|p| p.get())
                    .and_then(|v| v.as_ref().ok())
                    .ok_or("还没有可导入的规则")?;
                let added = c.lab_merge_rules(s, preview)?;
                let skipped = preview.len() - added;
                self.lab_ui.task_ui.rule.preview = None;
                self.lab_back(c, w, cx);
                c.lab.msg(
                    k,
                    format!("新增 {added} 条停用规则，跳过 {skipped} 条重复项。检查后可逐项开启"),
                    Tone::Good,
                );
            }
            E::Copy => {
                let text = engine::export(&list)?;
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                c.lab
                    .msg(k, "已复制本项目规则 JSON，未携带执行许可", Tone::Good);
            }
            E::Read(i) => self.lab_ui.task_ui.rule.page = i,
            E::ThisPage => {
                if c.lab.config.work.paused.contains(&s) {
                    return Err("当前项目规则已暂停".into());
                }
                c.lab_apply_page(k.target, false)?;
                c.lab.activity.seen.insert(k.target);
                self.lab_go(Section::RuleHits);
            }
        }
        Ok(())
    }
    pub(super) fn lab_rules(&self, c: &Core, k: Key, page: Section, m: &mut Panel, cx: &Cx) {
        let s = k.scope();
        let state = &c.lab.activity.rules;
        let form = &self.lab_ui.task_ui.rule;
        let list = entry(c, s);
        let paused = c.lab.config.work.paused.contains(&s);
        match page {
            Section::Rules => {
                m.title = "个人规则".into();
                m.toggle("暂停本项目个人规则", paused, action(L::Pause));
                let elegant = c.b.look(k.target.workspace).style == crate::prefs::Style::Elegant;
                if elegant {
                    m.button("", "新规则", "条件与操作", edit(E::New));
                    m.button("", "只读试算", "检查优先级", cmd(A::Go(Section::RuleTrial)));
                    m.button(
                        "",
                        "最近命中",
                        "查看执行记录",
                        cmd(A::Go(Section::RuleHits)),
                    );
                    m.line();
                    let enabled = list.iter().filter(|r| r.enabled).count();
                    m.section(format!("本项目  ·  已启用 {enabled} / {}", list.len()));
                } else {
                    m.keys([
                        ("新规则", edit(E::New), true),
                        control("只读试算", A::Go(Section::RuleTrial), false),
                        control("最近命中", A::Go(Section::RuleHits), false),
                    ]);
                }
                if state.reading.contains_key(&k.target) {
                    m.key("查看本页阅读正文", cmd(A::Go(Section::RuleReading)))
                }
                if state.undo.get(&s).is_some_and(|v| !v.is_empty()) {
                    m.key("撤销上次设置更改", edit(E::Undo))
                }
                if state.effects.iter().any(|(t, _)| *t == k.target) {
                    m.key("撤销最近一次缩放、固定或布局", edit(E::Restore))
                }
                if list.is_empty() {
                    m.explain("在此工作区和身份内按域名、扩展名或工作区应用偏好。优先级高的先匹配，同分时按保存顺序处理。",Tone::Subtle);
                }
                for r in list {
                    m.button(
                        if r.enabled { "●" } else { "○" },
                        short(&r.name, 24),
                        format!("优先级 {}", r.priority),
                        edit(E::Edit(r.id.clone())),
                    );
                    m.label(format!(
                        "{} · {}  {}",
                        short(&r.pattern, 22),
                        r.kind.title(),
                        short(&r.value, 24)
                    ));
                    m.toggle(
                        "启用此规则",
                        r.enabled,
                        edit(E::Enable(!r.enabled, r.id.clone())),
                    );
                }
                m.section("本地导入与导出");
                m.explain(
                    "兼容 4.0 规则。条件和目录会写入导出的 JSON，执行权限不随文件转移。",
                    Tone::Subtle,
                );
                m.input(Field::Lab(13));
                m.keys([
                    ("导入预览", edit(E::Import), false),
                    ("复制规则 JSON", edit(E::Copy), false),
                ]);
                m.keys([
                    control("工作流", A::Go(Section::Workflows), false),
                    control("任务中心", A::Go(Section::Tasks), false),
                ]);
            }
            Section::RuleEdit => {
                let Some(kind) = form.kind else { return };
                m.section("规则类型");
                m.chips(
                    K::ALL
                        .iter()
                        .map(|&k| (k.title().into(), edit(E::Kind(k)), k == kind))
                        .collect(),
                    4,
                );
                m.input(Field::Lab(23));
                m.label(match kind {
                    K::Workspace => "工作区名称",
                    K::Folder | K::Completed => "扩展名，用逗号分隔",
                    _ => "网站域名",
                });
                m.input(Field::Lab(2));
                if kind.has_value() {
                    m.label(kind.hint());
                    m.input(Field::Lab(3));
                }
                m.label("优先级  −10000 至 10000");
                m.input(Field::Lab(4));
                m.toggle("启用规则", form.enabled, edit(E::Flip));
                if kind.needs_confirmation() {
                    m.explain(
                        "此规则仅提出匹配建议。操作前仍需核实身份、站点权限和目标。",
                        Tone::Warn,
                    )
                }
                m.action("保存本项目规则", edit(E::Save));
                if form.editing.is_some() {
                    m.key("移除这条规则", edit(E::Remove))
                }
            }
            Section::RuleTrial => {
                m.section("只读试算 · 不会执行动作");
                if let Ok(name) = host(c, k.target) {
                    m.label(format!("网页 · {name}"));
                    trial(m, list, Trigger::Page(&name), paused);
                    m.label("同域外链");
                    trial(m, list, Trigger::External(&name), paused);
                }
                if let Some(ws) = c.b.space(k.target.workspace) {
                    m.label(format!("工作区 · {}", c.b.project_label(ws.id)));
                    trial(m, list, Trigger::Workspace(&ws.name), paused);
                }
                m.label("按单个扩展名测试下载");
                m.input(Field::Lab(28));
                let ext = self.text(Field::Lab(28), cx);
                if !ext.is_empty() {
                    trial(
                        m,
                        list,
                        Trigger::Download(ext.trim().trim_start_matches('.')),
                        paused,
                    );
                }
                if !paused && ready(c, k.target) {
                    m.line();
                    m.explain(
                        "下方按钮会单独执行符合条件的网页偏好，不触发下载、休眠、模型请求或脚本。",
                        Tone::Warn,
                    );
                    m.key("将网页偏好应用到本页", edit(E::ThisPage));
                }
            }
            Section::RuleImport => {
                let Some(value) = form.preview.as_ref().and_then(|p| p.get()) else {
                    m.status("正在读取本机文件，不执行其中的规则", Tone::Subtle);
                    return;
                };
                let preview = match value {
                    Ok(v) => v,
                    Err(e) => {
                        m.explain(e, Tone::Warn);
                        m.key("返回重新选择", cmd(A::Back));
                        return;
                    }
                };
                m.section(format!("将新增 {} 条规则", preview.len()));
                m.explain(
                    "所有规则停用，不会替换原有规则。请核对条件和路径。",
                    Tone::Warn,
                );
                for r in preview {
                    m.paragraph(format!(
                        "{} · {} · {} → {}",
                        r.name,
                        r.kind.title(),
                        r.pattern,
                        r.value
                    ));
                }
                m.key("确认导入为停用状态", edit(E::ConfirmImport));
            }
            Section::RuleHits => {
                let hits = state
                    .recent
                    .iter()
                    .filter(|(scope, ..)| *scope == s)
                    .collect::<Vec<_>>();
                if hits.is_empty() {
                    m.label("当前会话暂无命中记录")
                }
                for (_, at, id, message, tone) in hits {
                    let name = list
                        .iter()
                        .find(|v| &v.id == id)
                        .map_or("已移除规则", |r| r.name.as_str());
                    m.label(format!(
                        "{name}  ·  {} 秒前",
                        now().saturating_sub(*at) / 1000
                    ));
                    m.explain(message, *tone);
                }
            }
            Section::RuleReading => {
                if let Some(text) = state.reading.get(&k.target) {
                    compose::pages(m, text, form.page, |n| edit(E::Read(n)));
                } else {
                    m.status("原始文档已更换，请重新读取", Tone::Warn);
                }
            }
            _ => {}
        }
    }
}
