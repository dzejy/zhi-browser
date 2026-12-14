//! Logical pages survive view changes. Runtime identifiers and CEF state are
//! deliberately absent from durable snapshots.
use crate::{
    navigation::{self, HOME, public_link, validate},
    prefs::{ICONS, Layout, Prefs, SPACE_COLORS},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};
use zhi_data::Scope;
use zhi_intelligence::{Connection, Target};
mod session;
#[cfg(test)]
mod tests;
pub use session::*;
pub type Id = u64;
pub type Fallible<T = ()> = Result<T, String>;
pub const POPUP_START: u64 = 4_000_000_000_000;
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Node {
    pub name: String,
    pub address: String,
    pub favorite: bool,
    #[serde(default)]
    pub group: String,
}
pub fn valid_route(s: &str) -> bool {
    if matches!(s, "" | "pause") {
        return true;
    }
    let Some(rest) = s
        .strip_prefix("http://127.0.0.1:")
        .or_else(|| s.strip_prefix("socks5://127.0.0.1:"))
    else {
        return false;
    };
    rest.parse::<u16>()
        .is_ok_and(|p| p != 0 && p.to_string() == rest)
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Environment {
    pub id: Id,
    pub name: String,
    pub private: bool,
    pub proxy: String,
    pub nodes: Vec<Node>,
    #[serde(default)]
    pub recent: Vec<String>,
    #[serde(default)]
    pub binding: crate::network::Binding,
    #[serde(skip)]
    pub verified_name: String,
    #[serde(skip)]
    pub revision: u64,
    #[serde(skip)]
    pub applied: Option<u64>,
    #[serde(skip)]
    pub status: String,
    #[serde(skip)]
    pub confirmed: u64,
}
impl Environment {
    pub fn new(id: Id, name: String, private: bool, proxy: String) -> Self {
        let nodes = if proxy.is_empty() || proxy == "pause" {
            Vec::new()
        } else {
            vec![Node {
                name: proxy.clone(),
                address: proxy.clone(),
                favorite: true,
                group: String::new(),
            }]
        };
        Self {
            id,
            name,
            private,
            binding: crate::network::Binding::new_environment(&proxy),
            verified_name: String::new(),
            proxy,
            nodes,
            recent: vec![],
            revision: 1,
            applied: None,
            status: "等待网页引擎确认".into(),
            confirmed: 0,
        }
    }
    pub fn ready(&self) -> bool {
        self.applied == Some(self.revision) && self.proxy != "pause"
    }
    pub fn label(&self) -> &str {
        if !self.verified_name.is_empty() && self.ready() {
            return &self.verified_name;
        }
        match self.proxy.as_str() {
            "" => "直连",
            "pause" => "暂停联网",
            s => self
                .nodes
                .iter()
                .find(|n| n.address == s)
                .map_or(s, |n| n.name.as_str()),
        }
    }
    pub fn select(&mut self, address: String) -> Fallible<u64> {
        if !valid_route(&address) {
            return Err("仅支持本机 HTTP 或 SOCKS5 代理地址，例如 http://127.0.0.1:7890".into());
        }
        self.revision += 1;
        self.applied = None;
        self.confirmed = 0;
        self.verified_name.clear();
        self.status = "正在确认线路".into();
        self.proxy = address;
        Ok(self.revision)
    }
    pub fn confirm(&mut self, revision: u64, proxy: &str, ok: bool, message: String) -> bool {
        if revision != self.revision || proxy != self.proxy {
            return false;
        }
        self.applied = (ok && proxy != "pause").then_some(revision);
        self.confirmed = now();
        self.status = message;
        if self.ready()
            && !proxy.is_empty()
            && !self.binding.managed()
            && self.binding.choice != crate::network::Choice::System
        {
            self.recent.retain(|v| v != proxy);
            self.recent.insert(0, proxy.to_string());
            self.recent.truncate(10)
        }
        true
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Workspace {
    pub id: Id,
    pub name: String,
    pub icon: String,
    pub color: u32,
    pub environment: Id,
    pub active: Id,
    #[serde(default)]
    pub idle_minutes: Option<u32>,
    #[serde(default)]
    pub archive_hours: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub smart: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reviewed_pr: Vec<(Id, String)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folder_order: Vec<String>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub folder_icons: HashMap<String, String>,
    #[serde(default)]
    pub split: Vec<Id>,
    pub stacked: bool,
    pub ratio: u16,
    #[serde(default)]
    pub layout: Option<Layout>,
    #[serde(default)]
    pub engine: Option<crate::navigation::Link>,
    #[serde(default)]
    pub legacy_key: Option<String>,
    #[serde(skip)]
    pub previous: Id,
    #[serde(skip)]
    pub window: Id,
}
impl Workspace {
    pub fn new(id: Id, name: String, environment: Id, active: Id) -> Self {
        Self {
            id,
            name,
            icon: ICONS[(id as usize - 1) % ICONS.len()].into(),
            color: SPACE_COLORS[(id as usize - 1) % SPACE_COLORS.len()],
            environment,
            active,
            idle_minutes: None,
            archive_hours: None,
            smart: vec![],
            reviewed_pr: vec![],
            folder_order: vec![],
            folder_icons: HashMap::new(),
            split: vec![],
            stacked: false,
            ratio: 500,
            layout: None,
            engine: None,
            legacy_key: None,
            previous: 0,
            window: 1,
        }
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Tier {
    Favorite,
    Pinned,
    #[default]
    Today,
}
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Life {
    #[default]
    Lazy,
    Opening,
    Live,
    Sleeping,
    Closing,
    Failed,
}
#[derive(Clone, Default, Debug)]
pub struct Activity {
    pub memo_owners: HashSet<Id>,
    pub renderer: Option<(u32, std::time::Instant)>,
    pub life: Life,
    pub doc: Id,
    pub history_doc: Id,
    pub status: u16,
    pub get_document: bool,
    pub loading: bool,
    pub back: bool,
    pub forward: bool,
    pub muted: bool,
    pub playing: bool,
    pub pip: bool,
    pub streaming: bool,
    pub restricted: bool,
    pub dirty: bool,
    pub loading_since: u64,
    pub controlled: bool,
    pub transferring: bool,
    pub pending_get: bool,
    pub retry_url: Option<String>,
    pub origin_note: Option<String>,
    pub error: String,
    pub anchor: String,
    pub activity_seen: bool,
    pub dark: bool,
    pub captures: usize,
    pub zoom: u32,
    pub resume_scroll: Option<(String, i32)>,
    pub non_replayable: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Tab {
    pub id: Id,
    pub workspace: Id,
    pub environment: Id,
    pub url: String,
    pub title: String,
    #[serde(default)]
    pub follows: bool,
    #[serde(default)]
    pub glyph: String,
    pub tier: Tier,
    pub start: String,
    pub label: String,
    pub folder: String,
    pub protected: bool,
    pub scroll: i32,
    pub source: Option<Id>,
    // Grouping survives loss of the live page reference. Never used for navigation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub island: Option<Id>,
    pub last_used: u64,
    #[serde(default)]
    pub restored_from: Option<(Id, Id)>,
    #[serde(skip)]
    pub transient: Option<Id>,
    #[serde(skip)]
    pub act: Activity,
}
impl Tab {
    pub fn new(id: Id, workspace: Id, environment: Id, url: String) -> Self {
        let title = crate::center::title(&url);
        Self {
            id,
            workspace,
            environment,
            url,
            title,
            follows: false,
            glyph: String::new(),
            tier: Tier::Today,
            start: String::new(),
            label: String::new(),
            folder: String::new(),
            protected: false,
            scroll: 0,
            source: None,
            island: None,
            last_used: now(),
            restored_from: None,
            transient: None,
            act: Activity::default(),
        }
    }
    pub fn scope(&self) -> Scope {
        Scope {
            workspace: self.workspace,
            environment: self.environment,
        }
    }
    pub fn target(&self) -> Target {
        Target {
            workspace: self.workspace,
            environment: self.environment,
            tab: self.id,
            document: self.act.doc,
        }
    }
    pub fn internal(&self) -> bool {
        self.url.starts_with("zhi:")
    }
    pub fn display(&self) -> &str {
        if !self.label.is_empty() {
            &self.label
        } else if !self.title.is_empty() {
            &self.title
        } else {
            &self.url
        }
    }
    pub fn live(&self) -> bool {
        matches!(self.act.life, Life::Opening | Life::Live | Life::Failed)
    }
    pub fn keep_reason(&self) -> Option<&'static str> {
        if self.transient.is_some() {
            return Some("临时查阅中");
        }
        if self.protected {
            return Some("已保护");
        }
        if self.tier != Tier::Today {
            return Some("固定或常驻");
        }
        if self.act.controlled {
            return Some("Agent 控制中");
        }
        if self.act.transferring {
            return Some("文件传输中");
        }
        if self.act.dirty {
            return Some("未保存输入");
        }
        if self.act.restricted {
            return Some("页面含敏感输入或受保护媒体");
        }
        if !self.act.memo_owners.is_empty() {
            return Some("有未保存的笔记");
        }
        if self.act.playing || self.act.pip || self.act.streaming {
            return Some("媒体活动");
        }
        if self.act.loading || self.act.life == Life::Opening {
            return Some("正在加载");
        }
        if self.act.captures > 0 {
            return Some("资料采集中");
        }
        if self.act.non_replayable {
            return Some("禁止自动重放");
        }
        if self.live() && !self.act.activity_seen {
            return Some("等待页面状态");
        }
        None
    }
    pub fn durable(&self) -> bool {
        self.transient.is_none()
            && !self.act.non_replayable
            && persistable_url(&self.url)
            && (self.start.is_empty() || persistable_url(&self.start))
    }
    pub fn can_park(&self) -> bool {
        self.durable() && self.keep_reason().is_none() && self.act.life != Life::Closing
    }
    pub fn fresh(&self, id: Id) -> Self {
        Self {
            id,
            act: Activity::default(),
            ..self.clone()
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SessionCopy {
    pub id: Id,
    pub name: String,
    pub workspace: Id,
    pub stamp: u64,
    pub entries: Vec<Tab>,
    pub active: Id,
    pub pair: Vec<Id>,
    pub ratio: u16,
    pub stacked: bool,
    pub parked: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Provider {
    pub config: Connection,
    pub sealed: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Browser {
    version: u32,
    next_id: Id,
    pub prefs: Prefs,
    pub active: Id,
    #[serde(default)]
    pub totals: crate::center::Totals,
    #[serde(default)]
    pub network: crate::network::Catalog,
    pub workspaces: Vec<Workspace>,
    pub environments: Vec<Environment>,
    pub tabs: Vec<Tab>,
    pub closed: Vec<Tab>,
    pub archive: Vec<Tab>,
    pub sessions: Vec<SessionCopy>,
    #[serde(default)]
    pub providers: Vec<Provider>,
    #[serde(default)]
    pub recycled: Vec<Recycled>,
    #[serde(default)]
    pub preferred: HashMap<Id, Id>,
    #[serde(default)]
    pub lab_config: serde_json::Value,
    #[serde(skip)]
    pub previous: Id,
    #[serde(skip)]
    pub selected: BTreeSet<Id>,
    #[serde(skip)]
    pub generation: u64,
}
impl Default for Browser {
    fn default() -> Self {
        Self {
            version: 5,
            next_id: 2,
            totals: Default::default(),
            prefs: Prefs::default(),
            active: 1,
            network: Default::default(),
            workspaces: vec![Workspace::new(1, "日常".into(), 1, 1)],
            environments: vec![Environment::new(1, "日常".into(), false, "".into())],
            tabs: vec![Tab::new(1, 1, 1, HOME.into())],
            closed: vec![],
            archive: vec![],
            sessions: vec![],
            preferred: HashMap::new(),
            lab_config: serde_json::Value::Null,
            providers: vec![],
            recycled: vec![],
            previous: 0,
            selected: BTreeSet::new(),
            generation: 1,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewIdentity {
    Independent,
    Temporary,
    Share(Id),
}
impl Browser {
    pub fn allocate(&mut self) -> Id {
        let id = self.next_id;
        self.next_id += 1;
        id
    }
    pub fn engine(&self, ws: Id) -> (usize, &str, &str) {
        let custom = self.space(ws).and_then(|v| v.engine.as_ref());
        if let Some(v) = custom
            && let Some((i, (name, url))) = self
                .prefs
                .engines()
                .enumerate()
                .find(|(_, e)| e.0 == v.name && e.1 == v.url)
        {
            return (i, name, url);
        }
        let idx = self.prefs.engine;
        let (name, url) = self
            .prefs
            .engines()
            .nth(idx)
            .unwrap_or(crate::navigation::ENGINES[0]);
        (idx, name, url)
    }
    pub fn space(&self, id: Id) -> Option<&Workspace> {
        self.workspaces.iter().find(|w| w.id == id)
    }
    pub fn space_mut(&mut self, id: Id) -> Option<&mut Workspace> {
        self.workspaces.iter_mut().find(|w| w.id == id)
    }
    pub fn project_label(&self, id: Id) -> String {
        let Some(w) = self.space(id) else {
            return "已关闭的工作区".into();
        };
        if self
            .workspaces
            .iter()
            .any(|v| v.id != id && v.name.trim().eq_ignore_ascii_case(w.name.trim()))
        {
            format!("{} #{id}", w.name)
        } else {
            w.name.clone()
        }
    }
    pub fn identity_label(&self, id: Id) -> String {
        let Some(e) = self.env(id) else {
            return "已关闭的身份".into();
        };
        if self
            .environments
            .iter()
            .any(|v| v.id != id && v.name.trim().eq_ignore_ascii_case(e.name.trim()))
        {
            format!("{} #{id}", e.name)
        } else {
            e.name.clone()
        }
    }
    pub fn env(&self, id: Id) -> Option<&Environment> {
        self.environments.iter().find(|e| e.id == id)
    }
    pub fn env_mut(&mut self, id: Id) -> Option<&mut Environment> {
        self.environments.iter_mut().find(|e| e.id == id)
    }
    pub fn tab(&self, id: Id) -> Option<&Tab> {
        self.tabs.iter().find(|t| t.id == id)
    }
    pub fn tab_mut(&mut self, id: Id) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }
    pub fn current(&self, ws: Id) -> Option<&Tab> {
        self.tab(self.space(ws)?.active)
    }
    pub fn scope_private(&self, scope: Scope) -> bool {
        self.env(scope.environment).is_none_or(|e| e.private)
            || self.space(scope.workspace).is_none()
    }
    pub fn private(&self, id: Id) -> bool {
        self.tab(id).is_none_or(|t| self.scope_private(t.scope()))
    }
    pub fn resolve(&self, target: Target) -> Fallible<&Tab> {
        self.tab(target.tab)
            .filter(|t| t.target() == target)
            .ok_or_else(|| "原页面已关闭或导航，请重新选择".into())
    }
    pub fn in_space(&self, id: Id) -> impl Iterator<Item = &Tab> {
        self.tabs
            .iter()
            .filter(move |t| t.workspace == id && t.transient.is_none())
    }
    pub fn layout(&self, id: Id) -> &Layout {
        self.space(id)
            .and_then(|w| w.layout.as_ref())
            .unwrap_or_else(|| self.prefs.layout())
    }
    pub fn space_create(
        &mut self,
        name: &str,
        identity: NewIdentity,
        proxy: String,
    ) -> Fallible<Id> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) {
            return Err("工作区名称需要 1 至 80 个字符".into());
        }
        if !valid_route(&proxy) {
            return Err("线路格式无效，请保留空白或使用本机 HTTP、SOCKS5 代理".into());
        }
        let env = match identity {
            NewIdentity::Share(id) => self
                .env(id)
                .filter(|e| !e.private)
                .map(|e| e.id)
                .ok_or("仅可共享现存的普通环境")?,
            _ => {
                let id = self.allocate();
                self.environments.push(Environment::new(
                    id,
                    name.into(),
                    identity == NewIdentity::Temporary,
                    proxy,
                ));
                id
            }
        };
        let id = self.allocate();
        let tab = self.allocate();
        self.tabs.push(Tab::new(tab, id, env, HOME.into()));
        self.workspaces
            .push(Workspace::new(id, name.into(), env, tab));
        self.switch(id)?;
        Ok(id)
    }
    pub fn switch(&mut self, id: Id) -> Fallible {
        if self.space(id).is_none() {
            return Err("找不到此工作区".into());
        }
        if id != self.active {
            self.previous = self.active;
            self.active = id;
            self.selected.clear();
            self.generation += 1;
        }
        Ok(())
    }
    pub fn activate(&mut self, id: Id) -> Fallible {
        let ws = self.tab(id).ok_or("页面已关闭")?.workspace;
        self.switch(ws)?;
        self.focus_in(ws, id)
    }
    pub fn focus_in(&mut self, ws: Id, id: Id) -> Fallible {
        let space = self.space(ws).ok_or("工作区已关闭")?;
        if self.tab(id).is_some_and(|t| t.transient.is_some()) {
            return Err("请先将查阅页转为正式标签".into());
        }
        if !space.split.contains(&id) && self.tab(id).is_none_or(|t| t.workspace != ws) {
            return Err("此页面不在目标工作区或分屏".into());
        }
        let t = self.tab_mut(id).ok_or("页面已关闭")?;
        t.last_used = now();
        let w = self.space_mut(ws).ok_or("工作区已关闭")?;
        if !w.split.contains(&id) {
            w.split.clear()
        }
        if w.active != id {
            w.previous = w.active;
            w.active = id;
            self.generation += 1;
        }
        Ok(())
    }
    pub fn open(
        &mut self,
        ws: Id,
        url: &str,
        source: Option<Id>,
        private: bool,
        front: bool,
    ) -> Fallible<Id> {
        let url = validate(url)?;
        let mut environment = self.space(ws).ok_or("工作区已移除")?.environment;
        if let Some(origin) = source {
            let t = self
                .tab(origin)
                .filter(|t| t.workspace == ws)
                .ok_or("来源已关闭或不属于此工作区")?;
            environment = t.environment;
        }
        let env = self.env(environment).ok_or("原浏览环境不存在")?;
        if private && !env.private {
            let mut temporary =
                Environment::new(0, "无痕".into(), true, env.binding.offline_address());
            temporary.binding = env.binding.clone();
            temporary.binding.startup = false;
            temporary.nodes = env.nodes.clone();
            environment = self.allocate();
            temporary.id = environment;
            self.environments.push(temporary)
        }
        let id = self.allocate();
        let mut tab = Tab::new(id, ws, environment, url);
        tab.source = source;
        tab.island = source.filter(|&origin| {
            self.tab(origin)
                .is_some_and(|p| p.scope() == tab.scope() && !p.internal() && p.transient.is_none())
        });
        if self.prefs.hands.new_adjacent
            && let Some(i) = self.tabs.iter().position(|v| Some(v.id) == source)
        {
            self.tabs.insert(i + 1, tab)
        } else {
            self.tabs.push(tab)
        }
        if front {
            self.focus_in(ws, id)?
        }
        self.generation += 1;
        Ok(id)
    }
    pub fn glance(&mut self, origin: Target, url: &str, window: Id) -> Fallible<Id> {
        self.resolve(origin)?;
        let url = crate::navigation::checked_web(url)?;
        let id = self.open(origin.workspace, &url, Some(origin.tab), false, false)?;
        self.tab_mut(id).unwrap().transient = Some(window);
        Ok(id)
    }
    pub fn promote(&mut self, id: Id, owner: Id) -> Fallible<Id> {
        let t = self
            .tab_mut(id)
            .filter(|t| t.transient == Some(owner))
            .ok_or("临时页面的宿主已改变")?;
        t.transient = None;
        let ws = t.workspace;
        self.generation += 1;
        Ok(ws)
    }
    pub fn duplicate(&mut self, id: Id) -> Fallible<Id> {
        let t = self.tab(id).ok_or("原标签已关闭")?;
        if t.act.non_replayable {
            return Err("此内容不允许重放".into());
        }
        let (ws, url, scroll) = (t.workspace, t.url.clone(), t.scroll);
        let copy = self.open(ws, &url, Some(id), false, true)?;
        self.tab_mut(copy).unwrap().scroll = scroll;
        Ok(copy)
    }
    pub fn reopen_in(&mut self, id: Id, target: Id) -> Fallible<Id> {
        let t = self.tab(id).ok_or("原标签已关闭")?;
        if self.private(id)
            || t.transient.is_some()
            || t.act.non_replayable
            || t.act.dirty
            || t.act.loading
            || t.live() && (!t.act.get_document || !t.act.activity_seen)
            || self
                .space(target)
                .and_then(|s| self.env(s.environment))
                .is_none_or(|e| e.private)
        {
            return Err("无痕、表单或不可重放页面不能跨环境重开".into());
        }
        let url = public_link(&t.url).ok_or("仅可重新打开不含查询或临时令牌的普通网址")?;
        self.open(target, &url, None, false, true)
    }
    pub fn pair(&mut self, ws: Id, pages: Vec<Id>, stacked: bool) -> Fallible {
        if !(2..=4).contains(&pages.len())
            || pages.iter().collect::<HashSet<_>>().len() != pages.len()
            || pages.iter().any(|id| {
                self.tab(*id)
                    .is_none_or(|t| t.internal() || t.transient.is_some())
            })
        {
            return Err("请选择 2 至 4 个不同的网页标签".into());
        }
        if pages
            .iter()
            .any(|id| self.private(*id) != self.private(pages[0]))
        {
            return Err("普通与无痕页面分开对照".into());
        }
        let window = self.space(ws).ok_or("原工作区已关闭")?.window;
        if pages
            .iter()
            .filter_map(|p| self.tab(*p))
            .any(|t| self.space(t.workspace).is_none_or(|w| w.window != window))
        {
            return Err("页面在另一窗口，请先合并窗口".into());
        }
        let w = self.space_mut(ws).unwrap();
        if !pages.contains(&w.active) {
            w.active = pages[0]
        }
        w.split = pages;
        w.stacked = stacked;
        self.generation += 1;
        Ok(())
    }
    pub fn unpair(&mut self, ws: Id) -> Fallible {
        let home = self.in_space(ws).next().ok_or("没有原工作区页面")?.id;
        let active = self.space(ws).unwrap().active;
        let stay = self.tab(active).is_some_and(|t| t.workspace == ws);
        let w = self.space_mut(ws).unwrap();
        w.split.clear();
        if !stay {
            w.active = home
        }
        self.generation += 1;
        Ok(())
    }

    pub fn close(&mut self, id: Id, remember: bool) -> Fallible<Tab> {
        let index = self
            .tabs
            .iter()
            .position(|t| t.id == id)
            .ok_or("原页面已经关闭")?;
        let private = self.private(id);
        let tab = self.tabs.remove(index);
        if !tab.internal() && tab.transient.is_none() {
            for child in self
                .tabs
                .iter_mut()
                .filter(|t| t.source == Some(id) && t.scope() == tab.scope())
            {
                child.island = Some(id);
            }
        }
        let adjacent = if self.prefs.hands.close_policy == 0 {
            None
        } else {
            let eligible = |t: &&Tab| t.workspace == tab.workspace && t.transient.is_none();
            let left = self.tabs[..index].iter().rev().find(eligible);
            let right = self.tabs[index..].iter().find(eligible);
            (if self.prefs.hands.close_policy == 1 {
                right.or(left)
            } else {
                left.or(right)
            })
            .map(|v| v.id)
        };
        self.selected.remove(&id);
        if !private && remember && tab.durable() {
            self.closed.insert(0, tab.fresh(id));
            self.closed.truncate(64);
        }
        if self.in_space(tab.workspace).next().is_none() {
            self.open(tab.workspace, HOME, None, false, false)?;
        }
        for w in &mut self.workspaces {
            w.split.retain(|&t| t != id);
            if w.split.len() < 2 {
                w.split.clear()
            }
            if w.active == id
                || (w.split.is_empty()
                    && !self
                        .tabs
                        .iter()
                        .any(|t| t.workspace == w.id && t.id == w.active))
            {
                w.active = w
                    .split
                    .first()
                    .copied()
                    .or(adjacent.filter(|_| w.id == tab.workspace))
                    .unwrap_or_else(|| {
                        self.tabs
                            .iter()
                            .filter(|t| t.workspace == w.id && t.transient.is_none())
                            .max_by_key(|t| (t.id == w.previous, t.last_used))
                            .map_or(0, |t| t.id)
                    });
            }
        }
        if private
            && !self.tabs.iter().any(|t| t.environment == tab.environment)
            && !self
                .workspaces
                .iter()
                .any(|w| w.environment == tab.environment)
        {
            self.environments.retain(|e| e.id != tab.environment)
        }
        self.generation += 1;
        Ok(tab)
    }
    pub fn restore_closed(&mut self, idx: usize) -> Fallible<Id> {
        let t = self.closed.get(idx).ok_or("找不到可恢复的标签")?;
        if self.scope_private(t.scope()) {
            return Err("原环境不可用，请选择环境后重开".into());
        }
        let id = self.allocate();
        let copy = self.closed.remove(idx).fresh(id);
        self.tabs.push(copy);
        self.activate(id)?;
        Ok(id)
    }
    pub fn reorder(&mut self, from: Id, to: Id) -> Fallible {
        let a = self
            .tabs
            .iter()
            .position(|v| v.id == from)
            .ok_or("原标签已移除")?;
        let b = self
            .tabs
            .iter()
            .position(|v| v.id == to)
            .ok_or("目标已移除")?;
        if self.tabs[a].workspace != self.tabs[b].workspace
            || self.tabs[a].tier != self.tabs[b].tier
        {
            return Err("只能在同一工作区与固定分组内排序".into());
        }
        let tab = self.tabs.remove(a);
        self.tabs.insert(b, tab);
        self.generation += 1;
        Ok(())
    }
    pub fn safe_to_sleep(&self, id: Id) -> Fallible {
        let t = self.tab(id).ok_or("页面已关闭")?;
        if id >= POPUP_START {
            return Err("站点弹出窗口不能自动重放".into());
        }
        if self.private(id) {
            return Err("无痕页保持当前临时会话".into());
        }
        if !t.durable() {
            return Err("此页不能自动重放".into());
        }
        if self
            .workspaces
            .iter()
            .any(|w| w.active == id || w.split.contains(&id))
        {
            return Err("正在使用或并排对照".into());
        }
        if let Some(reason) = t.keep_reason() {
            return Err(reason.into());
        }
        if t.act.life != Life::Live {
            return Err("尚未加载或已休眠".into());
        }
        Ok(())
    }
    pub fn checkpoint(
        &mut self,
        ws: Id,
        name: &str,
        root: Option<Id>,
        before: &HashSet<Id>,
    ) -> Fallible<Id> {
        let w = self.space(ws).ok_or("无有效工作区")?;
        if self.private(w.active) {
            return Err("无痕页面不能建立持久现场".into());
        }
        let mut entries: Vec<_> = self
            .in_space(ws)
            .filter(|t| !self.private(t.id) && t.durable())
            .filter(|t| {
                if let Some(r) = root {
                    if t.id == r || before.contains(&t.id) || !t.can_park() {
                        return false;
                    }
                    let mut next = t.source;
                    for _ in 0..self.tabs.len() {
                        if next == Some(r) {
                            return true;
                        }
                        next = next.and_then(|s| self.tab(s)).and_then(|v| v.source);
                        if next.is_none() {
                            break;
                        }
                    }
                    false
                } else {
                    true
                }
            })
            .map(|t| t.fresh(t.id))
            .collect();
        if entries.is_empty() {
            return Err("没有可收起的页面，原有标签、固定项、表单和媒体均已保留".into());
        }
        if let Some(r) = root {
            let origin = self
                .tab(r)
                .filter(|t| t.workspace == ws && !self.private(r) && t.durable())
                .ok_or("出发页不可用")?;
            entries.insert(0, origin.fresh(r));
        }
        let copy = SessionCopy {
            id: self.next_id,
            name: name.into(),
            workspace: ws,
            stamp: now(),
            entries,
            active: w.active,
            pair: w.split.clone(),
            ratio: w.ratio,
            stacked: w.stacked,
            parked: root.is_some(),
        };
        if self.sessions.len() >= 256 {
            return Err("已有 256 个工作现场，请先移除不再需要的记录".into());
        }
        let id = self.allocate();
        self.sessions.insert(0, copy);
        Ok(id)
    }
    pub fn resume(&mut self, id: Id, copy: bool) -> Fallible<Id> {
        let snap = self
            .sessions
            .iter()
            .find(|s| s.id == id)
            .ok_or("现场记录已清理")?
            .clone();
        if snap.entries.iter().any(|t| self.scope_private(t.scope())) {
            return Err("部分现场需要选择原环境".into());
        }
        let target = if copy {
            let env = self
                .space(snap.workspace)
                .ok_or("原工作区已移除")?
                .environment;
            let name = snap.name.chars().take(70).collect::<String>();
            let new = self.space_create(
                &format!("{name} · 副本"),
                NewIdentity::Share(env),
                String::new(),
            )?;
            self.tabs.retain(|t| t.workspace != new);
            new
        } else {
            snap.workspace
        };
        let mut ids = HashMap::new();
        let mut created = vec![];
        for tab in &snap.entries {
            let existing = if copy {
                None
            } else {
                self.in_space(target)
                    .find(|v| {
                        v.environment == tab.environment
                            && v.url == tab.url
                            && (v.id == tab.id || v.restored_from == Some((snap.id, tab.id)))
                    })
                    .map(|t| t.id)
            };
            let new = existing.unwrap_or_else(|| {
                let n = self.allocate();
                let mut restored = tab.fresh(n);
                restored.workspace = target;
                restored.restored_from = Some((snap.id, tab.id));
                created.push((n, tab.source));
                self.tabs.push(restored);
                n
            });
            ids.insert(tab.id, new);
        }
        for (id, source) in created {
            let parent = source.and_then(|prev| {
                ids.get(&prev).copied().or_else(|| {
                    self.tab(prev)
                        .filter(|t| t.workspace == target && !copy)
                        .map(|t| t.id)
                })
            });
            let t = self.tab_mut(id).unwrap();
            t.source = parent;
            t.island = parent.or(t.island);
        }
        let pair = snap
            .pair
            .iter()
            .filter_map(|k| ids.get(k).copied())
            .collect::<Vec<_>>();
        self.switch(target)?;
        let first = *ids
            .get(&snap.active)
            .or_else(|| ids.get(&snap.entries.first()?.id))
            .ok_or("没有可用记录")?;
        self.focus_in(target, first)?;
        if pair.len() > 1 {
            self.pair(target, pair, snap.stacked)?;
            self.space_mut(target).unwrap().ratio = snap.ratio;
        }
        Ok(target)
    }
    /// Serializable copy contains no plaintext secrets or acquired runtime capabilities.
    pub fn snapshot(&self) -> Self {
        let mut out = self.clone();
        out.environments.retain(|e| !e.private);
        for env in &mut out.environments {
            if env.binding.choice == crate::network::Choice::System {
                env.proxy.clear();
            } else if env.binding.managed() {
                env.proxy = "pause".into()
            }
        }
        out.network.external.retain(|v| {
            out.workspaces
                .iter()
                .any(|w| w.id == v.workspace && w.environment == v.environment)
                && out.environments.iter().any(|e| e.id == v.environment)
        });
        out.workspaces
            .retain(|w| out.environments.iter().any(|e| e.id == w.environment));
        out.tabs.retain(|t| {
            !self.private(t.id) && t.durable() && (self.prefs.restore || t.tier != Tier::Today)
        });
        out.closed
            .retain(|t| t.durable() && !self.scope_private(t.scope()));
        out.archive
            .retain(|t| t.durable() && !self.scope_private(t.scope()));
        for s in &mut out.sessions {
            s.entries
                .retain(|t| t.durable() && !self.scope_private(t.scope()))
        }
        out.sessions.retain(|s| {
            !s.entries.is_empty() && out.workspaces.iter().any(|w| w.id == s.workspace)
        });
        out.preferred
            .retain(|id, _| out.workspaces.iter().any(|w| w.id == *id));
        if out.workspaces.is_empty() {
            let id = out.allocate();
            out.environments
                .push(Environment::new(id, "日常".into(), false, "".into()));
            out.workspaces
                .push(Workspace::new(id, "日常".into(), id, id));
        }
        if out.space(out.active).is_none() {
            out.active = out.workspaces[0].id
        }
        let allowed: HashSet<Id> = out.tabs.iter().map(|t| t.id).collect();
        for t in &mut out.tabs {
            if t.source.is_some_and(|s| !allowed.contains(&s)) {
                t.source = None
            }
        }
        for w in &mut out.workspaces {
            w.split.retain(|k| allowed.contains(k));
            if w.split.len() < 2 {
                w.split.clear()
            }
            if !out.tabs.iter().any(|t| t.workspace == w.id) {
                let id = out.next_id;
                out.next_id += 1;
                out.tabs
                    .push(Tab::new(id, w.id, w.environment, HOME.into()))
            }
            if !w.split.contains(&w.active)
                && !out
                    .tabs
                    .iter()
                    .any(|t| t.workspace == w.id && t.id == w.active)
            {
                w.active = out.tabs.iter().find(|t| t.workspace == w.id).unwrap().id;
                w.split.clear()
            }
        }
        out
    }
    pub fn parse(s: &str) -> Fallible<Self> {
        let mut b: Self = serde_json::from_str(s).map_err(|_| "会话资料格式异常，已保护原件")?;
        b.prefs.upgrade_palette();
        let envs = b.environments.iter().map(|v| v.id).collect::<HashSet<_>>();
        let spaces = b.workspaces.iter().map(|v| v.id).collect::<HashSet<_>>();
        let tabs = b.tabs.iter().map(|v| v.id).collect::<HashSet<_>>();
        let valid = |t: &Tab| {
            t.id > 0
                && envs.contains(&t.environment)
                && spaces.contains(&t.workspace)
                && t.durable()
        };
        if b.version != 5
            || !b.recycled_valid()
            || b.next_id >= POPUP_START
            || b.space(b.active).is_none()
            || b.workspaces.is_empty()
            || spaces.len() != b.workspaces.len()
            || tabs.len() != b.tabs.len()
            || envs.len() != b.environments.len()
            || !b.prefs.valid()
            || b.environments.iter().any(|e| {
                e.id == 0
                    || e.id >= b.next_id
                    || e.private
                    || !valid_route(&e.proxy)
                    || e.nodes.iter().any(|n| !valid_route(&n.address))
            })
            || b.workspaces.iter().any(|w| {
                w.id == 0
                    || w.id >= b.next_id
                    || !envs.contains(&w.environment)
                    || !tabs.contains(&w.active)
                    || !(150..=850).contains(&w.ratio)
                    || w.layout.as_ref().is_some_and(|l| !l.valid())
                    || w.engine
                        .as_ref()
                        .is_some_and(|l| !navigation::valid_entry(l, true))
                    || w.split.len() > 4
                    || w.split.iter().collect::<HashSet<_>>().len() != w.split.len()
                    || w.split.iter().any(|k| !tabs.contains(k))
                    || (!w.split.is_empty() && (!w.split.contains(&w.active) || w.split.len() < 2))
                    || !b.in_space(w.id).any(|_| true)
                    || (!w.split.contains(&w.active)
                        && b.tab(w.active).is_none_or(|t| t.workspace != w.id))
            })
            || b.tabs
                .iter()
                .chain(b.closed.iter())
                .chain(b.archive.iter())
                .chain(b.sessions.iter().flat_map(|s| s.entries.iter()))
                .any(|t| !valid(t) || t.id >= b.next_id && t.id < POPUP_START)
        {
            return Err("会话版本、身份或网址校验失败，文件保持原样".into());
        }
        b.network.validate()?;
        for env in &mut b.environments {
            let pristine_daily = env.id == 1 && env.name == "日常" && !env.private
                && env.nodes.is_empty() && env.recent.is_empty() && b.network.sources.is_empty();
            env.binding.restore_default(&env.proxy, pristine_daily)?;
            env.revision = 1;
            env.status = "等待网页引擎确认".into();
            if env.binding.needs_check() {
                env.proxy = "pause".into();
                env.status = "打开前将核对线路".into()
            }
        }
        for w in &mut b.workspaces {
            w.window = 1
        }
        // Engine-generated popup IDs belong only to their originating process.
        for old in tabs.iter().filter(|id| **id >= POPUP_START) {
            let n = b.allocate();
            b.tab_mut(*old).unwrap().id = n;
            for t in &mut b.tabs {
                if t.source == Some(*old) {
                    t.source = Some(n)
                }
            }
            for w in &mut b.workspaces {
                if w.active == *old {
                    w.active = n
                }
                for id in &mut w.split {
                    if *id == *old {
                        *id = n
                    }
                }
            }
        }
        b.generation = 1;
        Ok(b)
    }
}
