//! Durable work sessions are lists of navigation metadata. A replay can never
//! gain a live permission, a running download or a web automation lease.
use super::*;

pub fn persistable_url(url: &str) -> bool {
    if url.starts_with("zhi:") {
        return validate(url).is_ok();
    }
    if url.len() > 16384 || !zhi_data::safe_link(url).is_ok_and(|clean| clean == url) {
        return false;
    }
    // Some applications place access credentials after a hash-router path.
    if let Some((_, frag)) = url.split_once('#')
        && let Some((_, query)) = frag.split_once('?')
    {
        let synthetic = format!("https://example.invalid/?{query}");
        if !zhi_data::safe_link(&synthetic).is_ok_and(|url| url == synthetic) {
            return false;
        }
    }
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Recycled {
    pub workspace: Workspace,
    pub position: usize,
    pub removed: u64,
    pub tabs: Vec<Tab>,
    closed: Vec<Tab>,
    archive: Vec<Tab>,
    sessions: Vec<SessionCopy>,
    provider: Option<Id>,
}

impl Browser {
    pub fn recycled_valid(&self) -> bool {
        let mut used = self.workspaces.iter().map(|w| w.id).collect::<HashSet<_>>();
        let mut tab_ids = self.tabs.iter().map(|t| t.id).collect::<HashSet<_>>();
        for item in &self.recycled {
            let w = &item.workspace;
            if w.id == 0
                || w.id >= self.next_id
                || !used.insert(w.id)
                || self.env(w.environment).is_none_or(|e| e.private)
                || !(150..=850).contains(&w.ratio)
                || w.layout.as_ref().is_some_and(|l| !l.valid())
                || w.engine
                    .as_ref()
                    .is_some_and(|l| !navigation::valid_entry(l, true))
                || item.tabs.is_empty()
            {
                return false;
            }
            if item
                .tabs
                .iter()
                .chain(&item.closed)
                .chain(&item.archive)
                .chain(item.sessions.iter().flat_map(|s| &s.entries))
                .any(|t| {
                    t.workspace != w.id
                        || self.env(t.environment).is_none_or(|e| e.private)
                        || !t.durable()
                        || t.id == 0
                        || t.id >= self.next_id && t.id < POPUP_START
                })
            {
                return false;
            }
            if item.sessions.iter().any(|s| s.workspace != w.id)
                || item.tabs.iter().any(|t| !tab_ids.insert(t.id))
            {
                return false;
            }
        }
        true
    }
    /// Keep the original scope IDs so saved notes and references stay accessible.
    pub fn prepare_removal(&self, id: Id, win: Id) -> Fallible<Option<Recycled>> {
        let (position, ws) = self
            .workspaces
            .iter()
            .enumerate()
            .find(|(_, s)| s.id == id && s.window == win)
            .ok_or("工作区已移动")?;
        if self.workspaces.iter().filter(|s| s.window == win).count() < 2 {
            return Err("需保留本窗口最后一个工作区".into());
        }
        if self
            .tabs
            .iter()
            .any(|t| t.workspace == id && t.transient.is_some())
        {
            return Err("请先处理这个工作区中的查阅页或小窗".into());
        }
        if self.in_space(id).any(|t| {
            t.act.dirty
                || !t.act.memo_owners.is_empty()
                || t.act.controlled
                || t.act.transferring
                || t.act.captures != 0
                || t.protected
                || t.act.playing
                || t.act.loading
        }) {
            return Err("请先处理未保存输入、媒体、任务、保护或授权".into());
        }
        if self.env(ws.environment).is_none_or(|e| e.private) {
            return Ok(None);
        }
        let mut workspace = ws.clone();
        let tabs = self
            .in_space(id)
            .filter(|t| t.durable() && !self.private(t.id))
            .map(|t| t.fresh(t.id))
            .collect::<Vec<_>>();
        if tabs.is_empty() {
            return Err("请先新建普通标签，以便移除后能恢复此工作区".into());
        }
        if !tabs.iter().any(|t| t.id == workspace.active) {
            workspace.active = tabs[0].id
        }
        workspace.split.retain(|k| tabs.iter().any(|t| t.id == *k));
        if workspace.split.len() < 2 || !workspace.split.contains(&workspace.active) {
            workspace.split.clear()
        }
        let owned = |entries: &Vec<Tab>| {
            entries
                .iter()
                .filter(|t| t.workspace == id && t.durable())
                .cloned()
                .collect()
        };
        Ok(Some(Recycled {
            workspace,
            position,
            removed: now(),
            tabs,
            closed: owned(&self.closed),
            archive: owned(&self.archive),
            sessions: self
                .sessions
                .iter()
                .filter(|s| s.workspace == id)
                .cloned()
                .collect(),
            provider: self.preferred.get(&id).copied(),
        }))
    }
    pub fn finish_removal(&mut self, id: Id, copy: Option<Recycled>) {
        self.tabs.retain(|t| t.workspace != id);
        self.workspaces.retain(|w| w.id != id);
        self.sessions.retain(|s| s.workspace != id);
        self.closed.retain(|t| t.workspace != id);
        self.archive.retain(|t| t.workspace != id);
        self.preferred.remove(&id);
        if let Some(copy) = copy {
            self.recycled.insert(0, copy)
        }
        if self.active == id {
            self.active = self.workspaces[0].id
        }
        self.generation += 1;
    }
    pub fn restore_space(&mut self, id: Id, win: Id) -> Fallible {
        let pos = self
            .recycled
            .iter()
            .position(|item| item.workspace.id == id)
            .ok_or("找不到原工作区")?;
        let source = &self.recycled[pos];
        if self.space(id).is_some()
            || self
                .env(source.workspace.environment)
                .is_none_or(|e| e.private)
        {
            return Err("原环境不可用，未使用其他线路".into());
        }
        let mut item = self.recycled.remove(pos);
        item.workspace.window = win;
        // IDs from popup browsers are local to the process that created them.
        for popup in item
            .tabs
            .iter()
            .filter(|t| t.id >= POPUP_START)
            .map(|t| t.id)
            .collect::<Vec<_>>()
        {
            let n = self.allocate();
            for t in &mut item.tabs {
                if t.id == popup {
                    t.id = n
                }
                if t.source == Some(popup) {
                    t.source = Some(n)
                }
            }
            if item.workspace.active == popup {
                item.workspace.active = n
            }
            for k in &mut item.workspace.split {
                if *k == popup {
                    *k = n
                }
            }
        }
        self.workspaces
            .insert(item.position.min(self.workspaces.len()), item.workspace);
        self.tabs.extend(item.tabs);
        self.closed.extend(item.closed);
        self.archive.extend(item.archive);
        self.sessions.extend(item.sessions);
        if let Some(key) = item.provider {
            self.preferred.insert(id, key);
        }
        self.switch(id)
    }
    pub fn restore_archive(&mut self, id: Id) -> Fallible<Id> {
        let index = self
            .archive
            .iter()
            .position(|t| t.id == id)
            .ok_or("归档记录已移动")?;
        let t = &self.archive[index];
        if self.scope_private(t.scope()) || !t.durable() {
            return Err("原环境不可用，保留归档".into());
        }
        let n = self.allocate();
        let mut t = self.archive.remove(index).fresh(n);
        t.last_used = now();
        self.tabs.push(t);
        self.activate(n)?;
        Ok(n)
    }
    pub fn to_archive(&self, when: Id) -> Vec<Id> {
        self.tabs
            .iter()
            .filter(|t| {
                let delay = self
                    .space(t.workspace)
                    .and_then(|w| w.archive_hours)
                    .unwrap_or(self.prefs.archive_hours) as u64
                    * 3_600_000;
                delay > 0
                    && t.url != HOME
                    && !self.private(t.id)
                    && t.can_park()
                    && when.saturating_sub(t.last_used) >= delay
                    && !self
                        .workspaces
                        .iter()
                        .any(|w| w.active == t.id || w.split.contains(&t.id))
            })
            .map(|t| t.id)
            .take(12)
            .collect()
    }
}

#[derive(Clone, Debug)]
pub struct Trail {
    pub root: Target,
    pub origin: String,
    pub offset: i32,
    pub before: HashSet<Id>,
}
pub struct PendingPark {
    pub version: u64,
    pub session: Id,
    pub trail: Trail,
    pub active: Id,
    pub pages: Vec<(Target, String, u64)>,
}

impl Browser {
    pub fn trail(&self, ws: Id) -> Fallible<Trail> {
        let page = self
            .current(ws)
            .filter(|t| t.workspace == ws)
            .ok_or("请选择本工作区的一页作为出发页")?;
        if page.act.non_replayable || page.act.loading {
            return Err("请等待可返回的页面加载完成".into());
        }
        Ok(Trail {
            root: page.target(),
            origin: page.url.clone(),
            offset: page.scroll,
            before: self.in_space(ws).map(|t| t.id).collect(),
        })
    }
    pub fn park_request(&mut self, trail: &Trail) -> Fallible<PendingPark> {
        let origin = self.resolve(trail.root)?;
        if origin.url != trail.origin {
            return Err("出发页已导航，请重新记录起点".into());
        }
        let ws = origin.workspace;
        let label = origin.display().chars().take(55).collect::<String>();
        let active = self.current(ws).ok_or("原工作区已关闭")?.id;
        let session = self.checkpoint(ws, &label, Some(trail.root.tab), &trail.before)?;
        let snap = self.sessions.first_mut().unwrap();
        snap.entries[0].scroll = trail.offset;
        let pages = snap
            .entries
            .iter()
            .skip(1)
            .map(|t| t.id)
            .collect::<Vec<_>>()
            .into_iter()
            .filter_map(|id| self.tab(id))
            .map(|t| (t.target(), t.url.clone(), t.last_used))
            .collect();
        Ok(PendingPark {
            version: 0,
            session,
            trail: trail.clone(),
            active,
            pages,
        })
    }
    pub fn ready_to_park(&self, request: &PendingPark, ws: Id) -> Fallible<Vec<Id>> {
        if ws != request.trail.root.workspace
            || self.current(ws).is_none_or(|t| t.id != request.active)
            || !self.sessions.iter().any(|s| s.id == request.session)
            || self.resolve(request.trail.root).is_err()
            || self
                .tab(request.trail.root.tab)
                .is_none_or(|t| t.url != request.trail.origin)
        {
            return Err("现场已保存，出发页或选择已改变，原标签均保留".into());
        }
        Ok(request
            .pages
            .iter()
            .filter_map(|(target, url, used)| {
                self.resolve(*target)
                    .ok()
                    .filter(|t| {
                        t.url == *url
                            && t.can_park()
                            && t.last_used == *used
                            && t.workspace == ws
                            && !self.private(t.id)
                            && !self
                                .workspaces
                                .iter()
                                .any(|w| w.id != ws && w.split.contains(&t.id))
                    })
                    .map(|t| t.id)
            })
            .collect())
    }
}
