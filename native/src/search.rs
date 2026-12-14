//! Address suggestions, local command palette and desktop search. The selected
//! row is a stable typed key, never an index in an asynchronous response.
use crate::{
    geometry::{Grid, Rect, rect},
    model::*,
    navigation::{self, ENGINES},
    paint::*,
    panel::{Panel, Tone},
    prefs::Tool,
    runtime::{Core, Notice, Purpose},
    shell::{Cx, Shell, hwnd},
    shortcuts::{CATALOG, Origin},
    spaces::{GroupOp, Op as SpaceOp, Way, WindowForm},
    storage::Update,
    ui::*,
};
use gpui::{self as g, Window};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use zhi_data::{Kind, Record, Scope};
use zhi_intelligence::Target;
mod actions;
mod catalog;
mod desktop;
mod display;
mod query;
pub use query::caution as requires_review;
pub fn matches_tool(t: Tool, q: &str) -> bool {
    format!(
        "{} {:?} {} {}",
        t.label(),
        t,
        t.shortcut(),
        query::aliases(t)
    )
    .to_lowercase()
    .contains(q)
}
mod online;
pub use catalog::{Edit as CatalogOp, Editor as Catalog};
pub use online::valid_endpoint;

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub endpoint: Option<String>,
    pub suggest: bool,
    pub tabs: bool,
    pub closed: bool,
    pub history: bool,
    pub bookmarks: bool,
    pub notes: bool,
    pub text: bool,
    pub downloads: bool,
    pub commands: bool,
    pub other: bool,
    pub default: Way,
    pub desktop: Way,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            endpoint: None,
            suggest: true,
            tabs: true,
            closed: true,
            history: true,
            bookmarks: true,
            notes: true,
            text: true,
            downloads: true,
            commands: true,
            other: false,
            default: Way::Tab,
            desktop: Way::Little,
        }
    }
}
impl Options {
    fn include(&self, kind: Kind) -> bool {
        match kind {
            Kind::Bookmark => self.bookmarks,
            Kind::History => self.history,
            Kind::Excerpt | Kind::Note => self.notes,
            Kind::Source | Kind::Snapshot => self.text,
            Kind::Download => self.downloads,
            Kind::Task => false,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Suggested(usize),
    Organize,
    Research,
    Tab(Id),
    Closed(Id),
    Record(Id, u64),
    Command(usize),
    Tool(Tool),
    Web(usize),
    Url,
    Ask,
    Local,
    Space(Id),
    Folder(Id),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    Catalog(CatalogOp),
    Choose(u64, Key),
    Mode(Way),
    SearchHere(bool),
    New,
    Settings,
    Toggle(u8),
    SetWay(bool, Way),
    Close,
    QueryEngine(usize),
    Restore(u64),
    Forget,
}
fn intent(op: Op) -> Intent {
    Intent::Search(op)
}
pub struct Seed {
    pub target: Target,
    pub initial: String,
    pub origin: Option<Origin>,
}
pub struct Handoff {
    pub catalog: Id,
    pub from: Id,
    pub row: Option<Record>,
    pub shift: bool,
    pub target: Target,
    pub key: Key,
    pub query: String,
    pub way: Way,
    pub origin: Option<Origin>,
    pub request: Id,
}
#[derive(Clone, Debug)]
struct Item {
    key: Key,
    kind: &'static str,
    title: String,
    note: String,
}
#[derive(Default)]
pub struct Finder {
    catalog: Id,
    remote: Option<online::Remote>,
    target: Option<Target>,
    field: Option<Field>,
    pub origin: Option<Origin>,
    way: Option<Way>,
    items: Vec<Item>,
    records: Vec<Record>,
    selected: Option<Key>,
    query: String,
    serial: u64,
    waiting: Option<(Instant, Arc<AtomicBool>)>,
    token: Option<Id>,
    cancel: Option<Arc<AtomicBool>>,
    pub error: String,
    pub inline: Rect,
    skip: usize,
    pub displayed: usize,
    pub dismissed: Option<(Field, String)>,
    pub window: bool,
    pub orphan: Vec<(u64, Scope, String)>,
    next_orphan: u64,
    pub capture: Option<Id>,
    pub only_new: bool,
    pub sent: Option<Instant>,
    pub sending: Option<Id>,
}
impl Finder {
    pub fn rescue(&mut self, s: Scope, text: String) {
        if text.trim().is_empty() || text.len() > 8192 {
            return;
        }
        self.orphan
            .retain(|(_, from, prior)| from != &s || prior != &text);
        self.next_orphan = self.next_orphan.wrapping_add(1);
        self.orphan.insert(0, (self.next_orphan, s, text));
        self.orphan.truncate(8);
    }
    fn cancel(&mut self) {
        if let Some(c) = self.cancel.take() {
            c.store(true, Ordering::Release)
        }
        self.waiting = None;
        self.token = None;
        self.remote = None;
    }
    pub fn clear(&mut self) {
        self.cancel();
        self.target = None;
        self.field = None;
        self.items.clear();
        self.records.clear();
        self.selected = None;
        self.query.clear();
        self.error.clear();
        self.inline = Rect::default();
        self.skip = 0;
        self.displayed = 0;
        self.only_new = false;
        self.way = None;
        self.serial = self.serial.wrapping_add(1)
    }
    pub fn visible(&self) -> bool {
        self.field.is_some() && !self.items.is_empty()
    }
    pub fn inline_field(&self) -> Option<Field> {
        self.field.filter(|v| {
            matches!(
                v,
                Field::Address | Field::Home | Field::Search | Field::Lens
            )
        })
    }
    pub fn clear_source(&mut self, s: Scope, host: &str) {
        let ids = self
            .records
            .iter()
            .filter(|r| r.scope == s && (host.is_empty() || navigation::host(&r.url) == host))
            .map(|r| r.id)
            .collect::<HashSet<_>>();
        self.forget(s, Some(&ids))
    }
    pub fn forget(&mut self, s: Scope, ids: Option<&HashSet<Id>>) {
        if self.target.is_none_or(|v| scope(v) != s) {
            return;
        }
        self.cancel();
        self.records.retain(|r| match ids {
            Some(v) => !v.contains(&r.id),
            None => r.kind != Kind::History,
        });
        self.items
            .retain(|v| !matches!(v.key,Key::Record(id,_)if self.records.iter().all(|r|r.id!=id)));
        if self
            .selected
            .as_ref()
            .is_some_and(|v| !self.items.iter().any(|i| &i.key == v))
        {
            self.error = "已选项目被移除，请重新选择".into()
        }
    }
    pub fn submit(&self, shift: bool) -> Fallible<Submission> {
        if self.sending.is_some() {
            return Err("正在交由原窗口处理".into());
        }
        let source = self.target.ok_or("搜索来源已关闭")?;
        let field = self.field.ok_or("输入已取消")?;
        let key = self
            .selected
            .or_else(|| self.items.first().map(|v| v.key))
            .ok_or("请先输入内容")?;
        if !self.items.iter().any(|v| v.key == key) {
            return Err("已选项目发生变化，请重新选择".into());
        }
        let way = if shift {
            Way::Little
        } else {
            self.way.unwrap_or(Way::Tab)
        };
        Ok(Submission {
            source,
            field,
            key,
            way,
            catalog: self.catalog,
            query: self.query.clone(),
        })
    }
    fn change(&mut self, c: &Core, field: Field, target: Target, query: String) {
        let current = catalog::stamp(&c.b, target.workspace);
        if self.field == Some(field)
            && self.target == Some(target)
            && self.query == query
            && self.catalog == current
        {
            return;
        }
        let reset = self.catalog != current && self.target == Some(target) && self.query == query;
        self.catalog = current;
        self.cancel();
        self.serial = self.serial.wrapping_add(1);
        self.error.clear();
        if self.target != Some(target) || self.field != Some(field) {
            self.way = Some(if self.window {
                c.b.prefs.lookup.desktop
            } else {
                c.b.prefs.lookup.default
            })
        }
        self.target = Some(target);
        self.field = Some(field);
        self.query = query;
        self.skip = 0;
        self.selected = None;
        self.records.clear();
        self.rebuild(c);
        if reset {
            self.error = "搜索引擎或快捷词已变化，请重新选择".into();
            self.selected = Some(Key::Folder(0))
        }
        self.schedule_online(c);
        if query::Parsed::new(&self.query).wants_store()
            && !c.b.private(target.tab)
            && self.query.len() <= 4096
            && self.query.chars().all(|ch| !ch.is_control())
            && (!self.query.is_empty() || field == Field::Finder)
        {
            let active = Arc::new(AtomicBool::new(false));
            self.waiting = Some((Instant::now(), active.clone()));
            self.cancel = Some(active)
        }
    }
    fn begin_query(&mut self, c: &mut Core, window: Id) -> Fallible {
        if self
            .waiting
            .as_ref()
            .is_none_or(|(at, _)| at.elapsed() < Duration::from_millis(95))
        {
            return Ok(());
        }
        let Some((_, cancel)) = self.waiting.take() else {
            return Ok(());
        };
        let Some(target) = self.target else {
            return Ok(());
        };
        let s = scope(target);
        if c.b.resolve(target).is_err() || c.b.scope_private(s) {
            return Ok(());
        }
        let q = self.query.clone();
        let token = c.ticket();
        let filter = c.b.prefs.lookup.clone();
        c.store.run(window, token, move |db| {
            if cancel.load(Ordering::Acquire) {
                return Ok(Update::Superseded);
            }
            let rows = (|| -> Fallible<Vec<Record>> {
                let local = query::Parsed::new(&q);
                let mut out = Vec::new();
                for &kind in local.kinds() {
                    if kind.is_some_and(|v| !filter.include(v)) || cancel.load(Ordering::Acquire) {
                        continue;
                    }
                    let records = db
                        .find(zhi_data::Search {
                            scope: s,
                            kind,
                            query: local.text,
                            since_ms: local.since,
                            before_ms: local.before,
                            limit: 96,
                            ..Default::default()
                        })
                        .map_err(|e| e.to_string())?;
                    out.extend(
                        records
                            .into_iter()
                            .filter(|v| {
                                filter.include(v.kind) && !v.private && !v.excluded && v.scope == s
                            })
                            .take(36)
                            .map(|mut r| {
                                // A suggestion never retains the article or attachment.
                                r.body = String::new();
                                r.anchor = String::new();
                                r
                            }),
                    )
                }
                Ok(out)
            })();
            if cancel.load(Ordering::Acquire) {
                return Ok(Update::Superseded);
            }
            Ok(Update::Suggest {
                token,
                target,
                rows,
            })
        })?;
        self.token = Some(token);
        Ok(())
    }
    pub fn receive(&mut self, c: &Core, token: Id, target: Target, rows: Fallible<Vec<Record>>) {
        if self.token != Some(token) || self.target != Some(target) || c.b.resolve(target).is_err()
        {
            return;
        }
        self.token = None;
        if c.b.scope_private(scope(target)) {
            self.records.clear();
            return;
        }
        match rows {
            Ok(entries) => {
                self.records = entries;
                self.rebuild(c)
            }
            Err(reason) => self.error = format!("无法读取本机资料。{reason}"),
        }
    }
    fn rebuild(&mut self, c: &Core) {
        let Some(origin) = self.target else { return };
        let b = &c.b;
        let prefs = &b.prefs.lookup;
        let mut list = vec![];
        let q = self.query.trim();
        let filter = query::Parsed::new(q);
        let folded = filter.text.to_lowercase();
        let (engine, name, template) = b.engine(origin.workspace);
        let inline = self.inline_field().is_some();
        let private = b.private(origin.tab);
        let way = self.way.unwrap_or(Way::Tab);
        let allow_remote = |v: &Tab| {
            v.transient.is_none()
                && (v.scope() == scope(origin) || prefs.other && !private && !b.private(v.id))
        };
        let mut scored = vec![];
        let path = if q.is_empty() || filter.local() {
            None
        } else {
            classify(b, origin.workspace, self.field, q).ok()
        };
        let explicit_url = path.as_ref().is_some_and(|s| {
            q.contains("://")
                || q.starts_with("zhi:")
                || navigation::search(template, q).is_ok_and(|v| v != *s)
        });
        if (inline || self.only_new || explicit_url)
            && let Some(url) = &path
        {
            let is_url = explicit_url && self.field != Some(Field::Search);
            let verb = if inline && !self.window && way == Way::Tab {
                "访问"
            } else {
                way_label(way)
            };
            let title = if is_url {
                format!("{verb}  ·  {q}")
            } else {
                format!("用{}搜索  ·  {q}", name)
            };
            list.push(Item {
                key: Key::Url,
                kind: if is_url { "网址" } else { "联网" },
                title,
                note: if url.starts_with("zhi:") {
                    "本机页面".into()
                } else {
                    verb.into()
                },
            })
        }
        if let Some(remote) = &self.remote {
            for (i, term) in remote.values.iter().enumerate() {
                list.push(Item {
                    key: Key::Suggested(i),
                    kind: "建议",
                    title: term.clone(),
                    note: format!("{name} 搜索"),
                })
            }
        }
        if prefs.tabs && filter.wants_tabs() {
            for t in b
                .tabs
                .iter()
                .filter(|t| allow_remote(t) && t.id != origin.tab)
            {
                let Some(score) = score(&folded, t.display(), &t.url) else {
                    continue;
                };
                let label = if t.scope() == scope(origin) {
                    if t.act.life == Life::Sleeping {
                        "唤醒"
                    } else {
                        "切换"
                    }
                } else {
                    b.env(t.environment).map_or("其他身份", |e| e.name.as_str())
                };
                scored.push((
                    score + if t.scope() == scope(origin) { 0 } else { 7 },
                    t.last_used,
                    Item {
                        key: Key::Tab(t.id),
                        kind: "标签",
                        title: t.display().into(),
                        note: label.into(),
                    },
                ))
            }
        }
        if prefs.closed && !private && filter.wants_closed() {
            for t in b
                .closed
                .iter()
                .filter(|v| v.scope() == scope(origin))
                .take(64)
            {
                if let Some(score) = score(&folded, t.display(), &t.url) {
                    scored.push((
                        score + 4,
                        t.last_used,
                        Item {
                            key: Key::Closed(t.id),
                            kind: "关闭",
                            title: t.display().into(),
                            note: "恢复".into(),
                        },
                    ))
                }
            }
        }
        if !private {
            let mut seen = HashSet::new();
            for r in &self.records {
                if !filter.wants_store()
                    || !prefs.include(r.kind)
                    || r.scope != scope(origin)
                    || r.private
                    || r.excluded
                {
                    continue;
                }
                if r.kind == Kind::History && !seen.insert(&r.url) {
                    continue;
                }
                let label = match r.kind {
                    Kind::Note => "笔记",
                    Kind::Bookmark => "书签",
                    Kind::History => "历史",
                    Kind::Download => "下载",
                    Kind::Source => "正文",
                    Kind::Excerpt => "摘录",
                    Kind::Snapshot => "快照",
                    Kind::Task => "任务",
                };
                let note = if matches!(r.kind, Kind::History | Kind::Bookmark) {
                    navigation::host(&r.url)
                } else {
                    "打开资料".into()
                };
                let strength = score(&folded, &r.title, &r.url).unwrap_or(9);
                scored.push((
                    strength + 2,
                    r.updated_ms.max(0) as u64,
                    Item {
                        kind: label,
                        key: Key::Record(r.id, r.version),
                        title: if r.title.is_empty() {
                            r.url.clone()
                        } else {
                            r.title.clone()
                        },
                        note,
                    },
                ));
            }
        }
        if prefs.commands
            && (!inline || filter.only_commands())
            && !self.only_new
            && filter.wants_commands()
        {
            if ["整理当前标签", "整理今天", "整理标签"]
                .iter()
                .any(|s| s.starts_with(&folded) && !folded.is_empty())
            {
                scored.push((
                    0,
                    0,
                    Item {
                        key: Key::Organize,
                        kind: "命令",
                        title: "整理当前标签".into(),
                        note: "预览".into(),
                    },
                ))
            }
            if !private
                && ["对比当前选中的网页", "对比选中网页", "多页对比"]
                    .iter()
                    .any(|s| s.starts_with(&folded) && !folded.is_empty())
            {
                scored.push((
                    0,
                    0,
                    Item {
                        key: Key::Research,
                        kind: "研究",
                        title: "对比当前选中的网页".into(),
                        note: "草稿".into(),
                    },
                ))
            }
            let mut tools = HashSet::new();
            for &tool in b
                .prefs
                .recent_tools
                .iter()
                .chain(
                    [
                        Tool::Windows,
                        Tool::Library,
                        Tool::Proxy,
                        Tool::Tasks,
                        Tool::Settings,
                    ]
                    .iter(),
                )
                .chain(crate::prefs::all_tools().iter())
            {
                if !tools.insert(tool) || matches!(tool, Tool::Command | Tool::More) {
                    continue;
                }
                let key = b.prefs.shortcuts.tool_key(tool);
                if let Some(n) = score(
                    &folded,
                    tool.label(),
                    &format!("{tool:?} {key} {}", query::aliases(tool)),
                ) {
                    scored.push((
                        if q.is_empty() { 8 } else { n },
                        0,
                        Item {
                            key: Key::Tool(tool),
                            title: tool.label().into(),
                            kind: "工具",
                            note: key,
                        },
                    ))
                }
            }
            if !q.is_empty() {
                for (i, &(id, label, category, _, _)) in CATALOG.iter().enumerate() {
                    if matches!(id, "browser:desktop" | "command-palette:toggle") {
                        continue;
                    }
                    let key = crate::shortcuts::human(b.prefs.shortcuts.value(id));
                    let key = if query::caution(id) {
                        format!("{key}  核对")
                    } else {
                        key
                    };
                    if let Some(n) = score(&folded, label, &format!("{category} {key} {id}")) {
                        if scored.iter().any(|(_, _, v)| v.title == label) {
                            continue;
                        }
                        scored.push((
                            n,
                            0,
                            Item {
                                key: Key::Command(i),
                                kind: "命令",
                                title: label.into(),
                                note: key,
                            },
                        ))
                    }
                }
                if !private && !filter.local() {
                    for s in b.workspaces.iter().filter(|w| {
                        w.id != origin.workspace
                            && (w.environment == origin.environment || prefs.other)
                            && b.env(w.environment).is_some_and(|e| !e.private)
                    }) {
                        if let Some(n) = score(&folded, &s.name, "") {
                            scored.push((
                                n + 2,
                                0,
                                Item {
                                    key: Key::Space(s.id),
                                    kind: "工作区",
                                    title: s.name.clone(),
                                    note: b.env(s.environment).unwrap().name.clone(),
                                },
                            ))
                        }
                    }
                }
            }
        }
        scored.sort_by_key(|(rating, when, _)| (*rating, std::cmp::Reverse(*when)));
        for (_, _, row) in scored.into_iter().take(if inline { 8 } else { 64 }) {
            list.push(row)
        }
        if filter.local() && list.is_empty() {
            list.push(Item {
                key: Key::Local,
                kind: "本机",
                title: filter.empty().into(),
                note: "仅本机".into(),
            })
        }
        if !q.is_empty() && !self.only_new && !filter.local() {
            if !inline && !explicit_url {
                if list.is_empty() {
                    list.push(Item {
                        key: Key::Local,
                        kind: "本机",
                        title: "没有匹配的本机结果".into(),
                        note: "保留输入".into(),
                    })
                }
                list.push(Item {
                    key: Key::Web(engine),
                    kind: "联网",
                    title: format!("用{}搜索  ·  {q}", name),
                    note: way_label(way).into(),
                });
            }
            if !inline && !private {
                list.push(Item {
                    key: Key::Ask,
                    kind: "AI",
                    title: format!("写入提问草稿  ·  {q}"),
                    note: "不自动发送".into(),
                })
            }
        }
        // Once the user navigates the list, append late results below the
        // established order. Both the selected ID and pointer row are stable.
        if self.selected.is_some() {
            let mut sorted = Vec::new();
            for old in &self.items {
                if let Some(i) = list.iter().position(|v| v.key == old.key) {
                    sorted.push(list.remove(i))
                }
            }
            sorted.append(&mut list);
            list = sorted
        }
        self.items = list;
        self.keep_visible();
    }
    fn keep_visible(&mut self) {
        let n = self.displayed.max(1);
        self.skip = self.skip.min(self.items.len().saturating_sub(n));
        if let Some(key) = &self.selected
            && let Some(index) = self.items.iter().position(|i| &i.key == key)
        {
            if self.skip > index {
                self.skip = index
            } else if index >= self.skip + n {
                self.skip = index + 1 - n
            }
        }
    }
    pub fn arrow(&mut self, forward: bool) {
        if self.items.is_empty() {
            return;
        }
        let n = self.items.len();
        let i = self
            .selected
            .as_ref()
            .and_then(|k| self.items.iter().position(|v| v.key == *k))
            .map_or(if forward { 0 } else { n - 1 }, |v| {
                if forward {
                    (v + 1) % n
                } else {
                    (v + n - 1) % n
                }
            });
        self.error.clear();
        self.selected = Some(self.items[i].key);
        self.keep_visible();
    }
}
impl Drop for Finder {
    fn drop(&mut self) {
        self.cancel()
    }
}
pub struct Submission {
    pub catalog: Id,
    pub source: Target,
    pub field: Field,
    pub key: Key,
    pub way: Way,
    pub query: String,
}
fn scope(t: Target) -> Scope {
    Scope {
        workspace: t.workspace,
        environment: t.environment,
    }
}
fn way_label(way: Way) -> &'static str {
    match way {
        Way::Little => "小窗",
        Way::Tab => "标签",
        Way::Peek => "预览",
        Way::Web => "侧栏",
    }
}
fn classify(b: &Browser, ws: Id, field: Option<Field>, input: &str) -> Fallible<String> {
    let engine = b.engine(ws).2;
    if field == Some(Field::Search) {
        navigation::search(engine, input)
    } else {
        navigation::classify(input, engine, &b.prefs.aliases)
    }
}
pub fn local_request(s: &str) -> bool {
    query::Parsed::new(s).local()
}
fn score(token: &str, title: &str, extra: &str) -> Option<u8> {
    if token.is_empty() {
        return Some(4);
    }
    let title = title.to_lowercase();
    if token == title {
        return Some(0);
    }
    if title.starts_with(token) {
        return Some(1);
    }
    if title.contains(token) {
        return Some(3);
    }
    if !extra.is_empty() && extra.to_lowercase().contains(token) {
        return Some(5);
    }
    None
}

#[cfg(feature = "qa")]
impl Finder {
    pub fn trace(&self) -> serde_json::Value {
        serde_json::json!({"serial":self.serial,"field":format!("{:?}",self.field),"types":self.items.iter().map(|v|v.kind).collect::<Vec<_>>(),
            "keys":self.items.iter().map(|v|format!("{:?}",v.key)).collect::<Vec<_>>(),"selected":self.selected.map(|v|format!("{:?}",v)),
            "error":!self.error.is_empty(),"busy":self.waiting.is_some()||self.token.is_some(),"dismissed":self.dismissed.is_some(),
            "remote":self.remote.as_ref().map(|t|t.values.len()),"skip":self.skip,"count":self.items.len()})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ranking_is_predictable_with_late_records() {
        assert!(score("浏览", "浏览", "") < score("浏览", "浏览器", ""));
        assert!(score("z", "Zhi", "") < score("z", "浏览", "zhi"));
        assert_eq!(score("ai", "无关工具", ""), None);
        let mut f = Finder::default();
        f.field = Some(Field::Finder);
        f.target = Some(Target {
            workspace: 1,
            environment: 2,
            tab: 7,
            document: 9,
        });
        let row = |id| Item {
            key: Key::Record(id, 8),
            kind: "笔记",
            title: "本机".into(),
            note: String::new(),
        };
        f.items = vec![row(3), row(10), row(21)];
        f.displayed = 1;
        f.arrow(true);
        f.arrow(true);
        assert_eq!(f.skip, 1);
        f.items.insert(0, row(32));
        assert_eq!(f.submit(false).unwrap().key, Key::Record(10, 8));
        f.items.remove(2);
        assert!(f.submit(false).is_err());
        f.arrow(false);
        assert_eq!(f.submit(true).unwrap().way, Way::Little);
        let flag = Arc::new(AtomicBool::new(false));
        f.cancel = Some(flag.clone());
        f.clear();
        assert!(flag.load(Ordering::Acquire));
        assert!(f.submit(false).is_err())
    }
    #[test]
    fn undelivered_input_is_scoped_and_bounded() {
        let s = Scope {
            workspace: 12,
            environment: 4,
        };
        let mut f = Finder::default();
        for i in 0..30 {
            f.rescue(s, format!("手稿 {i}"))
        }
        assert_eq!(f.orphan.len(), 8);
        assert!(f.orphan.iter().all(|v| v.1 == s));
        let original = f.orphan[0].0;
        f.rescue(s, "手稿 29".into());
        assert!(f.orphan.iter().all(|v| v.0 != original));
        f.rescue(
            Scope {
                workspace: 12,
                environment: 5,
            },
            "手稿 29".into(),
        );
        assert_eq!(f.orphan.iter().filter(|v| v.2 == "手稿 29").count(), 2);
    }
}
