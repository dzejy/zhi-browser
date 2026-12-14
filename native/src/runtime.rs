//! GUI-thread authority. CEF gets effect commands only after the logical owner
//! has been resolved. No background callback can borrow the selected tab.
use crate::{
    geometry::Rect,
    model::*,
    navigation::{self, HOME},
    paint::Wallpaper,
    storage::{Response, Storage, Update},
};
use serde_json::Value;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet, VecDeque},
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};
use zhi_data::{Kind, Record, Scope};
use zhi_engine::{Action, Command, Event, Host, PageAction, Viewport};
use zhi_intelligence::{AgentHub, Research, Target};
mod layers;
pub(crate) mod protection;
mod suspend;

pub type Shared = Rc<RefCell<Core>>;
#[derive(Debug, Clone)]
pub enum Purpose {
    Lab(u64),
    Site(u64),
    SearchSelection,
    Excerpt,
    Read,
    Locate,
    ResumeScroll,
    Screen(bool),
    Agent(u64),
}
#[derive(Clone)]
pub struct ActionRef {
    pub window: Id,
    pub target: Target,
    pub task: Purpose,
    pub started: Instant,
}
pub enum Notice {
    Session(crate::lifetime::Signal),
    Configured(crate::configuration::Receipt),
    Recovery,
    RecallLittle,
    ChildLens(Target, Id),
    Exclusion(Scope, String),
    RevokePreview,
    ResearchKey(crate::search::Seed),
    SearchSubmit(Box<crate::search::Handoff>),
    SearchApplied(Id, Fallible),
    Hotkey(crate::shortcuts::Signal),
    Message(String),
    Browser(Event),
    Done(ActionRef, Event),
    Library(Response),
    Parked(bool),
    Closed(Id, Option<Scope>),
    Switch(Id),
    Relaunch,
    External(crate::external::Launch),
    Stored(u64, bool),
    Removed(Scope, std::sync::Arc<HashSet<Id>>),
    HistoryCleared(Scope),
}
#[derive(Clone, Debug)]
struct View {
    keys: u64,
    window: Id,
    viewport: Viewport,
    blocked: bool,
    holes: Vec<[i32; 5]>,
    pending_cut: bool,
    features: Option<(bool, bool, bool, bool, u64, u64)>,
}
pub fn number(v: &Value) -> u64 {
    v.as_u64()
        .or_else(|| v.as_str()?.parse().ok())
        .or_else(|| v.as_f64().map(|n| n as u64))
        .unwrap_or(0)
}
pub fn string(v: &Value) -> String {
    v.as_str().unwrap_or("").to_owned()
}
pub fn flag(v: &Value) -> bool {
    v.as_bool().unwrap_or(false)
}
pub fn record(t: &Tab, kind: Kind) -> Record {
    Record {
        scope: t.scope(),
        kind,
        tab: t.id,
        document: t.act.doc,
        title: t.display().into(),
        url: if t.internal() {
            String::new()
        } else {
            t.url.clone()
        },
        position: t.scroll as i64,
        ..Record::default()
    }
}
pub struct Core {
    #[cfg(feature = "qa")]
    pub transitions: VecDeque<serde_json::Value>,
    #[cfg(feature = "qa")]
    pub swaps: u64,
    pub life: crate::lifetime::LifeCycle,
    pub hotkeys: crate::shortcuts::Hotkeys,
    pub art: crate::paint::PageArt,
    pub monitor: crate::performance::Monitor,
    pub root: PathBuf,
    pub b: Browser,
    pub net: crate::network::Network,
    pub hosts: crate::spaces::Hosts,
    pub tasks: tokio::runtime::Runtime,
    pub lab: crate::lab::Lab,
    pub sites: crate::site::Sites,
    pub updates: crate::center::update::Updates,
    pub transfers: crate::transfer::Transfers,
    pub store: Storage,
    pub wallpaper: Rc<Wallpaper>,
    pub skin: crate::theme::Skin,
    pub host: Host,
    pub osr: bool,
    pub hub: AgentHub,
    pub control: crate::control::Control,
    pub research: Research,
    discards: HashMap<Id, suspend::Pending>,
    parking_window: Option<(Id, Id, Instant)>,
    views: HashMap<Id, View>,
    pub(crate) routes: HashSet<Id>,
    requests: HashMap<Id, ActionRef>,
    pub boxes: HashMap<Id, VecDeque<Notice>>,
    pub next_window: Id,
    pub op: Id,
    pub version: u64,
    pub persist: u64,
    pub durable: u64,
    pub bookmarks: HashMap<Scope, Vec<Record>>,
    loaded_marks: HashSet<Scope>,
    pub errors: VecDeque<String>,
    live_transfers: HashSet<(Id, u64)>,
    pub shutting_down: bool,
    pub last_tick: Instant,
    dirty_since: Option<Instant>,
    last_pump: Instant,
}
impl Core {
    pub fn new(root: PathBuf, host: Host, osr: bool) -> Fallible<Self> {
        let (store, b) = Storage::open(&root)?;
        let wallpaper = Rc::new(Wallpaper::built_in());
        let tasks = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .max_blocking_threads(4)
            .enable_all()
            .thread_name("zhi-jobs")
            .build()
            .map_err(|e| e.to_string())?;
        let sites = crate::site::Sites::open(&root);
        let transfers = crate::transfer::Transfers::new(&root)?;
        Ok(Self {
            #[cfg(feature = "qa")]
            transitions: Default::default(),
            #[cfg(feature = "qa")]
            swaps: 0,
            life: Default::default(),
            hotkeys: Default::default(),
            art: Default::default(),
            monitor: Default::default(),
            root,
            b,
            net: Default::default(),
            hosts: Default::default(),
            store,
            wallpaper,
            skin: Default::default(),
            host,
            osr,
            lab: Default::default(),
            sites,
            updates: Default::default(),
            transfers,
            tasks,
            hub: AgentHub::default(),
            control: crate::control::Control::default(),
            research: Research::default(),
            discards: HashMap::new(),
            parking_window: None,
            views: HashMap::new(),
            routes: HashSet::new(),
            requests: HashMap::new(),
            boxes: HashMap::from([(1, VecDeque::new())]),
            next_window: 2,
            op: 1,
            version: 1,
            persist: 0,
            durable: 0,
            bookmarks: HashMap::new(),
            loaded_marks: HashSet::new(),
            errors: VecDeque::new(),
            live_transfers: HashSet::new(),
            shutting_down: false,
            last_tick: Instant::now(),
            dirty_since: Some(Instant::now()),
            last_pump: Instant::now(),
        })
    }
    pub fn ticket(&mut self) -> Id {
        self.op += 1;
        self.op
    }
    pub fn repaint(&mut self) {
        self.version += 1
    }
    pub fn changed(&mut self) {
        self.repaint();
        self.dirty_since.get_or_insert_with(Instant::now);
    }
    pub fn flush(&mut self) -> Fallible {
        if self.skin.saving() {
            return Err("正在保存偏好，请等待写入完成".into());
        }
        if self.dirty_since.is_none() {
            return Ok(());
        }
        self.store.persist(self.version, self.b.snapshot())?;
        self.persist = self.version;
        self.dirty_since = None;
        Ok(())
    }
    pub fn notify(&mut self, window: Id, notice: Notice) {
        // A late response must never execute in a different shell, even if that
        // shell has since inherited the same workspace.
        let key = if window == 0 && matches!(notice, Notice::Relaunch | Notice::Message(_)) {
            self.first_window()
        } else {
            window
        };
        if let Some(q) = self.boxes.get_mut(&key)
            && (q.len() < 1024 || !matches!(notice, Notice::Message(_)))
        {
            q.push_back(notice)
        }
    }
    pub fn error(&mut self, win: Id, error: impl ToString) {
        let message = error.to_string();
        if self.errors.front() != Some(&message) {
            self.errors.push_front(message.clone());
            self.errors.truncate(48)
        }
        self.notify(win, Notice::Message(message))
    }
    pub fn window_for(&self, tab: Id) -> Id {
        self.b
            .tab(tab)
            .and_then(|t| t.transient)
            .or_else(|| self.views.get(&tab).map(|v| v.window))
            .or_else(|| self.b.space(self.b.tab(tab)?.workspace).map(|w| w.window))
            .unwrap_or(1)
    }
    pub fn page(
        &mut self,
        win: Id,
        target: Target,
        action: PageAction,
        task: Purpose,
        lease: Id,
    ) -> Fallible<Id> {
        let t = self.b.resolve(target)?;
        if !self.life.interactive()
            || !t.act.error.is_empty()
            || self.discarding(t.id)
            || t.act.life != Life::Live
            || t.act.doc == 0
            || t.act.loading
            || !self.b.env(t.environment).is_some_and(Environment::ready)
        {
            return Err("等待页面和当前线路就绪后重试".into());
        }
        if t.act.restricted && !protection::allowed(&action, lease, t.act.pip) {
            return Err("当前页面含敏感输入或受保护媒体，已暂停采集与自动操作".into());
        }
        if self.requests.len() >= 64 {
            return Err("页面操作较多，请稍后重试".into());
        }
        let request = self.ticket();
        self.host.send(Command::Page {
            tab: target.tab,
            doc: target.document,
            request,
            lease,
            action,
        })?;
        self.requests.insert(
            request,
            ActionRef {
                window: win,
                target,
                task,
                started: Instant::now(),
            },
        );
        if let Some(t) = self.b.tab_mut(target.tab) {
            t.act.captures += 1
        }
        Ok(request)
    }
    pub fn act(&self, id: Id, action: Action) -> Fallible {
        let t = self.b.tab(id).ok_or("目标标签已关闭")?;
        if !t.live() || t.internal() {
            return Err("请先打开一个网页".into());
        }
        self.host.send(Command::Act { tab: id, action })
    }
    pub fn grant_end(&mut self, id: Id) {
        self.revoke_tab(id)
    }
    pub fn site_visible(&self, id: Id) -> bool {
        self.views.get(&id).is_some_and(|v| v.viewport.visible)
    }
    pub fn can_control(&self, tab: Id) -> bool {
        self.views.get(&tab).is_some_and(|v| {
            v.viewport.visible && !v.blocked && !v.pending_cut && v.holes.is_empty()
        })
    }
    pub fn track(&mut self, request: Id, a: ActionRef) {
        if let Some(t) = self.b.tab_mut(a.target.tab) {
            t.act.captures += 1
        }
        self.requests.insert(request, a);
    }
    pub fn navigate(&mut self, id: Id, url: &str) -> Fallible {
        let url = navigation::validate(url)?;
        let t = self.b.tab(id).ok_or("原页面已关闭")?;
        if t.act.dirty {
            return Err("此页有未提交的输入，建议在新标签中打开".into());
        }
        let internal = url.starts_with("zhi:");
        let env = t.environment;
        if !internal
            && t.live()
            && (self.life.offline()
                || self.b.env(env).is_none_or(|e| {
                    !e.ready()
                        || e.binding.temporary_until != 0 && e.binding.temporary_until <= now()
                }))
        {
            return Err("当前线路尚未就绪，未访问新地址。恢复线路后可重新提交".into());
        }
        self.grant_end(id);
        let t = self.b.tab_mut(id).ok_or("原页面已关闭")?;
        if t.live() {
            if internal {
                self.host.send(Command::Close { tab: id })?;
                t.act.life = Life::Closing;
            } else {
                // Submission alone is not a load. A rejected address may never produce a loading=false callback.
                self.host.send(Command::Navigate {
                    tab: id,
                    url: url.clone(),
                })?;
            }
        }
        t.scroll = 0;
        t.act.error.clear();
        t.act.retry_url = None;
        if internal || !t.live() {
            t.title = crate::center::title(&url);
            t.url = url;
        }
        self.changed();
        Ok(())
    }
    #[cfg(feature = "qa")]
    pub fn resource_counts(&self) -> Value {
        serde_json::json!({
            "live":self.b.tabs.iter().filter(|t|t.act.life==Life::Live).count(),
            "sleeping":self.b.tabs.iter().filter(|t|t.act.life==Life::Sleeping).count(),
            "lazy":self.b.tabs.iter().filter(|t|!t.internal()&&t.act.life==Life::Lazy).count(),
            "temporary":self.b.tabs.iter().filter(|t|t.transient.is_some()).count(),
            "hosts":self.boxes.len(),"pending":self.boxes.values().map(VecDeque::len).sum::<usize>(),
            "views":self.views.len(),"shown":self.views.values().filter(|v|v.viewport.visible).count(),
            "requests":self.requests.len(),"retiring":self.discards.len(),
            "downloads":self.transfer_busy(),"routes":self.routes.len(),"swaps":self.swaps
        })
    }
    pub fn close(&mut self, id: Id, remember: bool) -> Fallible {
        self.discards.remove(&id);
        self.art.release(id);
        self.grant_end(id);
        let win = self.window_for(id);
        if self.b.tab(id).is_some_and(Tab::live) {
            self.host.send(Command::Close { tab: id })?
        }
        let recovery = self
            .b
            .tab(id)
            .filter(|t| remember && t.transient.is_none() && !self.b.private(id))
            .map(Tab::scope);
        let t = self.b.close(id, remember)?;
        self.views.remove(&id);
        self.live_transfers.retain(|(owner, _)| *owner != id);
        if self.b.env(t.environment).is_none() {
            self.release_private(t.environment)?;
        }
        self.notify(win, Notice::Closed(id, recovery));
        self.changed();
        Ok(())
    }
    pub fn release_private(&mut self, env: Id) -> Fallible {
        self.lab_revoke_environment(env);
        self.transfer_route(env);
        self.net.release(env);
        if self.routes.remove(&env) {
            self.host.send(Command::Release { env })?
        }
        Ok(())
    }
    pub fn apply_filter(&self, env: Id) -> Fallible {
        self.site_filter(env)
    }
    pub fn save(&mut self, win: Id, row: Record) -> Fallible<Id> {
        if self.b.scope_private(row.scope) {
            return Err("无痕与临时环境不写入资料库".into());
        }
        let op = self.ticket();
        self.store.save(win, op, row)?;
        Ok(op)
    }
    pub fn read_marks(&mut self, scope: Scope) {
        if self.b.scope_private(scope) || !self.loaded_marks.insert(scope) {
            return;
        }
        if let Err(e) = self
            .store
            .query(0, 0, scope, Some(Kind::Bookmark), String::new())
        {
            self.loaded_marks.remove(&scope);
            self.error(1, e)
        }
    }
    fn invalidate_records(&mut self, s: Scope, records: &[Id]) {
        let ids = std::sync::Arc::new(records.iter().copied().collect::<HashSet<_>>());
        if let Some(rows) = self.bookmarks.get_mut(&s) {
            rows.retain(|r| !ids.contains(&r.id))
        }
        if ids.len() == 1 {
            self.lab_forget_record(s, records[0])
        } else {
            self.lab_forget_many(s, &ids)
        }
        self.refresh_marks(s);
        for queue in self.boxes.values_mut() {
            queue.push_back(Notice::Removed(s, ids.clone()))
        }
        self.repaint()
    }
    fn refresh_marks(&mut self, scope: Scope) {
        self.loaded_marks.remove(&scope);
        self.read_marks(scope)
    }
    pub fn detach_shell(&mut self, window: Id) {
        self.lab_index_context(window, 0);
        if !self.boxes.contains_key(&window) {
            return;
        }
        let preferred = self.hosts.landing.get(&window).copied();
        let leftover = self
            .b
            .tabs
            .iter()
            .filter(|t| t.transient == Some(window))
            .map(|t| t.id)
            .collect::<Vec<_>>();
        for id in leftover {
            let _ = self.b.promote(id, window);
        }
        for t in &mut self.b.tabs {
            t.act.memo_owners.remove(&window);
        }
        self.hosts.detach(window);
        self.lab_detach(window);
        self.boxes.remove(&window);
        let target = preferred
            .filter(|v| self.main_windows().any(|id| id == *v))
            .unwrap_or_else(|| self.first_window());
        for s in &mut self.b.workspaces {
            if s.window == window {
                s.window = target
            }
        }
        self.views.retain(|_, v| v.window != window);
        if self.parking_window.is_some_and(|v| v.0 == window) {
            self.parking_window = None
        }
        self.changed()
    }
    /// A child HWND is destroyed with its parent. Keep the parent alive until
    /// CEF confirms the last hidden child has moved to its parking window.
    pub fn prepare_exit(&mut self, window: Id, parent: isize) -> Fallible<bool> {
        self.flush()?;
        if let Some((owner, ..)) = self.parking_window {
            if owner == window {
                return Ok(false);
            }
            return Err("另一窗口正在移交标签，请稍后再试".into());
        }
        if self.boxes.len() <= 1 {
            if self.life.ending.is_some() {
                return Ok(false);
            }
            self.stop_control();
            self.changed();
            self.flush()?;
            self.life.ending = Some((window, self.persist, Instant::now()));
            return Ok(false);
        }
        let held: Vec<_> = self
            .views
            .iter()
            .filter_map(|(&id, v)| (v.window == window).then_some(id))
            .collect();
        for id in held {
            self.grant_end(id)
        }
        let request = self.ticket();
        self.host.send(Command::Park { parent, request })?;
        self.parking_window = Some((window, request, Instant::now()));
        self.repaint();
        Ok(false)
    }
    pub fn parking_window(&self, window: Id) -> bool {
        self.parking_window.is_some_and(|v| v.0 == window)
    }
    fn parked(&mut self, request: Id, success: bool) {
        if let Some((window, current, _)) = self.parking_window
            && current == request
        {
            self.parking_window = None;
            self.views.retain(|_, v| v.window != window);
            self.notify(window, Notice::Parked(success));
            self.repaint()
        }
    }
    fn same_surface(&self, window: Id, from: Id, to: Id, viewport: Viewport) -> bool {
        if self.osr
            || from == to
            || !viewport.visible
            || viewport.width < 1
            || viewport.height < 1
            || self.discarding(from)
            || self.discarding(to)
        {
            return false;
        }
        let (Some(a), Some(b)) = (self.b.tab(from), self.b.tab(to)) else {
            return false;
        };
        let Some(e) = self.b.env(a.environment) else {
            return false;
        };
        if !e.ready()
            || a.environment != b.environment
            || a.workspace != b.workspace
            || e.binding.temporary_until != 0 && e.binding.temporary_until <= now()
        {
            return false;
        }
        for t in [a, b] {
            if t.act.life != Life::Live
                || t.act.doc == 0
                || t.act.controlled
                || t.act.loading
                || t.internal()
                || t.transient.is_some()
                || !t.act.error.is_empty()
            {
                return false;
            }
            let Some(v) = self.views.get(&t.id) else {
                return false;
            };
            let expected = Viewport {
                visible: t.id == from,
                ..viewport
            };
            if v.window != window
                || v.viewport != expected
                || v.blocked
                || v.pending_cut
                || !v.holes.is_empty()
            {
                return false;
            }
        }
        true
    }
    /// Commit a proven single-pane transition from the input callback. The
    /// ordinary layout pass still checks size, policy and input capabilities.
    pub fn swap_visible(
        &mut self,
        window: Id,
        from: Id,
        to: Id,
        viewport: Viewport,
    ) -> Fallible<bool> {
        if self.shutting_down
            || self.parking_window(window)
            || !self.life.interactive()
            || !self.same_surface(window, from, to, viewport)
            || self
                .views
                .iter()
                .any(|(&id, v)| id != from && v.window == window && v.viewport.visible)
        {
            return Ok(false);
        }
        self.host.send(Command::Swap { from, to, viewport })?;
        self.views.get_mut(&from).unwrap().viewport.visible = false;
        self.views.get_mut(&to).unwrap().viewport = viewport;
        #[cfg(feature = "qa")]
        {
            self.swaps += 1;
        }
        Ok(true)
    }
    pub fn place(
        &mut self,
        window: Id,
        parent: isize,
        scale: f32,
        slots: &[(Id, Rect)],
        overlays: &[(Rect, f32)],
        blocked: bool,
        foreground: Option<(Id, Rect, f32)>,
    ) -> Fallible<bool> {
        if self.shutting_down || self.parking_window(window) {
            return Ok(false);
        }
        let mut pending = false;
        let slots = if !self.life.interactive() {
            &[][..]
        } else {
            slots
        };
        let mut updates = Vec::new();
        for (&id, v) in &self.views {
            if v.window == window && v.viewport.visible && !slots.iter().any(|&(k, _)| k == id) {
                updates.push((
                    id,
                    Viewport {
                        visible: false,
                        ..v.viewport
                    },
                ))
            }
        }
        // For two already-painted tabs with identical ownership and bounds,
        // commit visibility in a single CEF UI task. Hidden views with old
        // cuts and transitions across workspaces always take the slow path.
        if !blocked
            && foreground.is_none()
            && overlays.is_empty()
            && let ([(from, _)], [(to, area)]) = (updates.as_slice(), slots)
            && let viewport = area.viewport(parent, scale)
            && self.swap_visible(window, *from, *to, viewport)?
        {
            updates.clear();
        }
        for (tab, viewport) in updates {
            self.host.send(Command::Place { tab, viewport })?;
            if let Some(v) = self.views.get_mut(&tab) {
                v.viewport = viewport;
            }
        }
        for &(id, bounds) in slots {
            let Some(t) = self.b.tab(id) else { continue };
            if self.discarding(id)
                || t.internal()
                || t.act.life == Life::Closing
                || !bounds.visible()
            {
                continue;
            }
            let env = t.environment;
            let viewport = bounds.viewport(parent, scale);
            let mut holes = overlays
                .iter()
                .filter_map(|&(r, rad)| bounds.hole(r, scale, rad))
                .collect::<Vec<_>>();
            let mut blocked = blocked;
            if let Some((active, box_, radius)) = foreground
                && active != id
            {
                blocked = true;
                if let Some(h) = bounds.hole(box_, scale, radius) {
                    holes.push(h)
                }
            }
            let config = &self.b.prefs;
            let features = (t.act.doc > 0 && t.act.life == Life::Live).then_some((
                config.hands.alt_peek,
                t.transient.is_some(),
                self.b.look(t.workspace).style == crate::prefs::Style::Elegant,
                config.hands.gestures,
                t.act.doc,
                crate::center::context_code(&config.context_menu),
            ));
            let old = self.views.get(&id);
            let open = matches!(t.act.life, Life::Lazy | Life::Sleeping);
            if open {
                if id >= POPUP_START {
                    return Err("临时弹出页不能自动重放".into());
                }
                let e = self.b.env(env).ok_or("网页环境已移除")?;
                if !e.ready() {
                    continue;
                }
                self.host.send(Command::Open {
                    tab: id,
                    env,
                    private: e.private,
                    revision: e.revision,
                    proxy: e.proxy.clone(),
                    url: t.url.clone(),
                    viewport,
                    osr: self.osr,
                })?;
                let t = self.b.tab_mut(id).unwrap();
                if t.scroll > 0 {
                    t.act.resume_scroll = Some((t.url.clone(), t.scroll))
                }
                t.act.life = Life::Opening;
                t.act.loading = true;
                t.act.loading_since = now();
            }
            let transition =
                layers::stage(if open { None } else { old }, viewport, blocked, &holes);
            if let Some((lock, retained)) = transition.before {
                self.host.send(Command::Cuts {
                    tab: id,
                    blocked: lock,
                    holes: retained,
                })?;
            }
            if !open && old.is_none_or(|v| v.viewport != viewport) {
                self.host.send(Command::Place { tab: id, viewport })?;
            }
            pending |= transition.pending;
            if let Some((alt_click, escape, elegant, enabled, _, _)) = features
                && old.and_then(|v| v.features) != features
            {
                self.host.send(Command::PeekMode {
                    tab: id,
                    alt_click,
                    escape,
                    elegant,
                    menu: self
                        .b
                        .prefs
                        .context_menu
                        .iter()
                        .copied()
                        .filter(|v| *v < 128)
                        .collect(),
                })?;
                self.host.send(Command::Gestures { tab: id, enabled })?;
            }
            let keys = if features.is_some() {
                self.hotkeys.revision
            } else {
                0
            };
            if keys != 0 && old.is_none_or(|v| v.keys != keys || v.features != features) {
                self.host.send(Command::Shortcuts {
                    tab: id,
                    keys: self.hotkeys.app.clone(),
                })?;
            }
            self.views.insert(
                id,
                View {
                    keys,
                    window,
                    viewport,
                    holes,
                    blocked,
                    pending_cut: transition.pending,
                    features,
                },
            );
            if open {
                self.transfer_opened(id)
            }
        }
        Ok(pending)
    }
    fn storage_result(&mut self, response: Response) {
        if self.site_storage(&response) {
            return;
        }
        if response.op & crate::storage::FLUSH_OP != 0 {
            let version = response.op & !crate::storage::FLUSH_OP;
            self.design_written(version, response.result.is_ok());
            self.configuration_written(version, response.result.is_ok());
            if response.result.is_err() && version == self.persist {
                self.dirty_since = Some(Instant::now() + Duration::from_secs(4))
            }
            // Deliver the generic storage error first. The window that owns
            // this request can then explain what was retained and how to retry.
            if let Err(e) = &response.result
                && response.window == 0
            {
                self.error(1, format!("保存或读取未完成。{e}"));
            }
            for q in self.boxes.values_mut() {
                q.push_back(Notice::Stored(version, response.result.is_ok()))
            }
            if response.window == 0 && response.result.is_err() {
                return;
            }
        } else if self.control_storage(&response) {
            return;
        }
        let win = response.window;
        match &response.result {
            Ok(Update::Persisted(n)) => {
                self.durable = *n;
                return;
            }
            Ok(Update::Rows {
                scope,
                records,
                kind: Some(Kind::Bookmark),
                token: 0,
            }) => {
                self.bookmarks.insert(*scope, records.clone());
                self.repaint();
                return;
            }
            Ok(Update::Committed { record: r, .. }) => {
                if r.version > 1 {
                    self.lab_index_modified(r.scope, r.id)
                }
                if r.kind == Kind::Bookmark {
                    self.refresh_marks(r.scope)
                }
            }
            Ok(Update::Study(report)) => match report.as_ref() {
                crate::library::Report::Saved(r) => {
                    if r.version > 1 {
                        self.lab_index_modified(r.scope, r.id)
                    }
                    if r.kind == Kind::Bookmark {
                        self.refresh_marks(r.scope)
                    }
                }
                crate::library::Report::Deleted(scope, id, copies) => {
                    self.invalidate_records(*scope, &[*id]);
                    for copy in copies {
                        self.invalidate_records(copy.scope, &[copy.id])
                    }
                }
                _ => {}
            },
            Ok(Update::Removed(scope, id)) => self.invalidate_records(*scope, &[*id]),
            Ok(Update::Transfer(data))
                if data["action"] == "policy"
                    && data["saved"] == true
                    && data["share_allowed"].is_boolean() =>
            {
                for q in self.boxes.values_mut() {
                    q.push_back(Notice::RevokePreview)
                }
                self.repaint()
            }
            Ok(Update::Transfer(data)) if data["action"] == "policy" && data["blocked"] == true => {
                if let Ok(scope) = serde_json::from_value::<Scope>(data["scope"].clone())
                    && let Some(host) = data["host"].as_str()
                {
                    self.lab_site_blocked(scope, host);
                    let owners = self
                        .b
                        .tabs
                        .iter()
                        .filter(|t| {
                            t.scope() == scope
                                && (host.is_empty() || navigation::host(&t.url) == host)
                        })
                        .map(|t| t.id)
                        .collect::<Vec<_>>();
                    for id in owners {
                        self.grant_end(id)
                    }
                    for q in self.boxes.values_mut() {
                        q.push_back(Notice::Exclusion(scope, host.to_owned()))
                    }
                    self.repaint()
                }
            }
            Ok(Update::Imported(scope, ..)) => self.refresh_marks(*scope),
            Ok(Update::Cleared(scope, _)) => {
                for q in self.boxes.values_mut() {
                    q.push_back(Notice::HistoryCleared(*scope))
                }
                self.lab_recheck_scope(*scope);
                self.repaint()
            }
            Ok(Update::Pruned(scope, ids) | Update::Undone(scope, ids)) => {
                self.invalidate_records(*scope, ids)
            }
            Err(e) if win == 0 => {
                self.error(1, format!("保存或读取未完成。{e}"));
                return;
            }
            _ => {}
        }
        if win > 0 {
            self.notify(win, Notice::Library(response))
        }
    }
    pub fn pump(&mut self) {
        if self.shutting_down || self.last_pump.elapsed() < Duration::from_millis(5) {
            return;
        }
        self.last_pump = Instant::now();
        self.poll_lifetime();
        for _ in 0..128 {
            let Some(event) = self.host.poll() else { break };
            self.engine_event(event);
            if self.last_pump.elapsed() > Duration::from_millis(6) {
                break;
            }
        }
        if self.life.interactive() {
            self.hotkeys_poll()
        }
        self.performance_poll();
        if !self.life.offline() {
            self.network_poll()
        }
        self.poll_control();
        self.lab_poll();
        self.site_poll();
        self.transfer_poll();
        self.poll_companions();
        self.poll_updates();
        while let Some(response) = self.store.poll() {
            self.storage_result(response)
        }
        if !self.skin.saving()
            && self
                .dirty_since
                .is_some_and(|t| t.elapsed() > Duration::from_millis(160))
            && let Err(e) = self.flush()
        {
            self.dirty_since = Some(Instant::now() + Duration::from_secs(2));
            self.error(1, e)
        }
        if self.last_tick.elapsed() > Duration::from_secs(1) {
            self.last_tick = Instant::now();
            if let Some((_, req, when)) = self.parking_window
                && when.elapsed() > Duration::from_secs(8)
            {
                self.parked(req, false)
            }
            let late = self
                .requests
                .iter()
                .filter(|(_, a)| {
                    a.started.elapsed()
                        > Duration::from_secs(if matches!(a.task, Purpose::Screen(true)) {
                            90
                        } else {
                            25
                        })
                })
                .map(|(n, _)| *n)
                .collect::<Vec<_>>();
            for request in late {
                if let Some(a) = self.requests.get(&request) {
                    let target = a.target;
                    self.engine_event(Event {
                        kind: "error".into(),
                        tab: target.tab,
                        env: target.environment,
                        doc: target.document,
                        request,
                        data: serde_json::json!({"message":"等待网页回执超时，未自动重试"}),
                    });
                }
            }
            self.expire_suspends();
            for id in self.b.to_archive(now()) {
                if self.discarding(id) {
                    continue;
                }
                if self.lab_holds(id) {
                    continue;
                }
                if let Err(e) = self.archive(id) {
                    self.error(1, e);
                    break;
                }
            }
            let idle = self.idle_candidates(now());
            for id in idle {
                let _ = self.sleep(id);
            }
        }
    }
    fn finished(&mut self, n: Id) -> Option<ActionRef> {
        let a = self.requests.remove(&n)?;
        if let Some(t) = self.b.tab_mut(a.target.tab) {
            t.act.captures = t.act.captures.saturating_sub(1)
        }
        Some(a)
    }
    pub fn stop(&mut self) -> Fallible {
        if self.shutting_down {
            return Ok(());
        }
        self.shutting_down = true;
        self.hotkeys.stop();
        self.stop_control();
        self.lab_stop();
        self.site_stop();
        self.transfer_stop();
        let saved = self.store.finish(self.b.snapshot());
        let shutdown = self.host.shutdown();
        self.net.shutdown();
        saved.and(shutdown)
    }

    fn engine_event(&mut self, event: Event) {
        let id = event.tab;
        let win = self.window_for(id);
        let v = &event.data;
        let kind = event.kind.as_str();
        #[cfg(feature = "qa")]
        if matches!(
            kind,
            "navigating" | "error" | "loaded" | "document" | "created" | "closed" | "crashed"
        ) && let Some(t) = self.b.tab(id)
            && !self.b.private(id)
        {
            if self.transitions.len() >= 24 {
                self.transitions.pop_front();
            }
            let rev = self.b.env(t.environment).map(|e| (e.ready(), e.revision));
            self.transitions.push_back(serde_json::json!([
                id,
                event.doc,
                kind,
                rev,
                !t.act.error.is_empty(),
                t.act.pending_get,
                v["code"].as_i64(),
                v["status"].as_i64()
            ]));
        }
        if matches!(kind, "closed" | "crashed" | "document")
            && self.b.tab(id).is_some_and(|t| {
                t.environment == event.env && (event.doc >= t.act.doc || kind == "closed")
            })
        {
            self.art.release(id)
        }
        if self.suspend_event(&event) {
            return;
        }
        if kind == "parked" && id == 0 {
            self.parked(event.request, flag(&v["ok"]));
            return;
        }
        if kind == "download" {
            self.transfer_event(&event)
        }
        if self.site_event(&event) {
            return;
        }
        if kind == "route" {
            self.on_route(&event);
            return;
        }
        if kind == "relaunch" {
            let value = v["path"]
                .as_str()
                .filter(|v| !v.is_empty())
                .or_else(|| v["url"].as_str())
                .unwrap_or_default();
            let owner = self
                .b
                .space(self.b.active)
                .map(|s| s.window)
                .unwrap_or_else(|| self.first_window());
            if let Some(target) = crate::external::parse(value) {
                self.notify(owner, Notice::External(target))
            } else if value.is_empty() {
                self.notify(owner, Notice::Relaunch)
            } else {
                self.error(owner, "未打开不支持的外部链接或文档")
            }
            return;
        }
        if event.request != 0
            && matches!(
                kind,
                "capture" | "result" | "screenshot" | "error" | "observe" | "observed" | "located"
            )
        {
            if let Some(action) = self.finished(event.request) {
                if matches!(action.task, Purpose::Lab(_) | Purpose::Site(_)) {
                    let result = if event.tab != action.target.tab
                        || event.doc != action.target.document
                        || self.b.resolve(action.target).is_err()
                        || event.env != action.target.environment
                    {
                        Err("原页面已变更，操作已失效".into())
                    } else if event.kind == "error" {
                        Err(string(&event.data["message"]))
                    } else {
                        Ok(event.data)
                    };
                    match action.task {
                        Purpose::Lab(key) => self.lab_result(key, action.target, result),
                        Purpose::Site(key) => self.site_result(key, action.target, result),
                        _ => {}
                    }
                    return;
                }
                if let Purpose::Agent(id) = action.task {
                    self.control_result(id, &action, &event);
                    return;
                }
                if id != action.target.tab
                    || self.b.resolve(action.target).is_err()
                    || event.env != action.target.environment
                    || event.doc != action.target.document
                    || self.window_for(id) != action.window
                {
                    let target = action.target;
                    let rejected = Event {
                        kind: "error".into(),
                        tab: target.tab,
                        env: target.environment,
                        doc: target.document,
                        request: event.request,
                        data: serde_json::json!({"message":"原网页已变化，过期响应已丢弃"}),
                    };
                    self.notify(action.window, Notice::Done(action, rejected))
                } else {
                    self.notify(action.window, Notice::Done(action, event))
                }
            }
            return;
        }
        if id == 0 {
            if kind == "error" {
                self.error(1, string(&v["message"]))
            }
            return;
        }
        let Some(t) = self.b.tab(id) else {
            if kind == "popup" {
                let child = number(&v["child"]);
                if child >= POPUP_START && self.b.tab(child).is_none() {
                    let _ = self.host.send(Command::Close { tab: child });
                }
            }
            return;
        };
        if kind == "popup"
            && (!t.live()
                || t.act.doc == 0
                || event.doc != t.act.doc
                || t.environment != event.env
                || self.b.env(t.environment).is_none_or(|e| !e.ready()))
        {
            let child = number(&v["child"]);
            if child >= POPUP_START && self.b.tab(child).is_none() {
                let _ = self.host.send(Command::Close { tab: child });
            }
            return;
        }
        if t.environment != event.env && event.env != 0 {
            return;
        }
        if protection::needs_access(kind) && t.act.restricted {
            return;
        }
        if kind == "icon" {
            if t.live()
                && event.doc > 0
                && event.doc == t.act.doc
                && event.env == t.environment
                && !self.b.private(id)
            {
                self.art
                    .install(t.target(), v["png"].as_str().unwrap_or(""));
                self.repaint()
            }
            return;
        }
        if matches!(kind, "resource" | "protection") {
            if event.env == t.environment && event.doc != 0 && event.doc == t.act.doc {
                if kind == "protection" {
                    // Unknown or malformed reports must not re-enable a page.
                    let target = t.target();
                    let blocked = v["restricted"].as_bool().unwrap_or(true);
                    if let Some(t) = self.b.tab_mut(id) {
                        t.act.restricted = blocked;
                    }
                    if blocked {
                        self.grant_end(id);
                        self.lab_restricted(id);
                        self.cancel_captures(target);
                    }
                    self.repaint()
                }
                self.transfer_event(&event)
            }
            return;
        }
        if matches!(kind, "download" | "download_blocked") && event.env != t.environment {
            return;
        }
        if kind == "download_blocked" {
            if t.act.doc == event.doc || event.doc == 0 {
                self.notify(
                    self.window_for(id),
                    Notice::Message("同一地址已有下载任务，请在下载中心查看".into()),
                )
            }
            return;
        }
        if self.control_event(&event) {
            return;
        }
        let t = self.b.tab(id).unwrap();
        if kind == "closed" {
            self.views.remove(&id);
            self.grant_end(id);
            let t = self.b.tab_mut(id).unwrap();
            if t.act.life == Life::Closing {
                let sleep = t.act.anchor == "sleep";
                t.act = Activity::default();
                if sleep {
                    t.act.life = Life::Sleeping
                }
            } else {
                t.act.life = Life::Lazy;
                t.act.doc = 0;
                if t.id >= POPUP_START {
                    let _ = self.close(id, false);
                } else {
                    let t = self.b.tab_mut(id).unwrap();
                    t.act.life = Life::Failed;
                    t.act.error = "网页已停止，点击重新加载".into();
                }
            }
            self.repaint();
            return;
        }
        if t.act.life == Life::Closing {
            return;
        }
        if kind == "popup" {
            let child = number(&v["child"]);
            let (ws, env) = (t.workspace, t.environment);
            if child < POPUP_START || self.b.tab(child).is_some() {
                return;
            }
            let url = navigation::checked_web(&string(&v["url"]))
                .unwrap_or_else(|_| "about:blank".into());
            let mut new = Tab::new(child, ws, env, url);
            let transient = t.transient;
            let source = t.target();
            // Adopt the child CEF already created. Re-opening its URL as a
            // GET would break form popups, window.opener and session identity.
            new.transient = transient;
            new.act.non_replayable = true;
            new.act.life = Life::Opening;
            new.source = Some(id);
            self.b.tabs.push(new);
            self.transfer_opened(child);
            if let Some(owner) = transient {
                if self.boxes.contains_key(&owner) {
                    self.notify(owner, Notice::ChildLens(source, child))
                } else {
                    let _ = self.close(child, false);
                }
                self.changed();
                return;
            }
            if !self.b.prefs.background
                && flag(&v["foreground"])
                && self.b.space(ws).is_some_and(|w| w.active == id)
            {
                let _ = self.b.focus_in(ws, child);
            }
            self.changed();
            return;
        }
        if event.doc != 0 && t.act.doc != 0 && event.doc < t.act.doc && !matches!(kind, "download")
        {
            return;
        }
        if matches!(kind, "document" | "navigating" | "crashed") {
            self.grant_end(id)
        }
        let t = self.b.tab_mut(id).unwrap();
        match kind {
            "created" => {
                t.act.life = Life::Live;
                t.act.error.clear();
            }
            "navigating" => {
                t.act.pending_get = v["method"].as_str() == Some("GET");
                t.act.loading = true;
                t.act.loading_since = now();
                t.act.error.clear();
                t.act.retry_url = None;
            }
            "document" => {
                if event.doc == 0 || event.doc == t.act.doc {
                    return;
                }
                let url = string(&v["url"]);
                let method = string(&v["method"]);
                let valid = navigation::checked_web(&url).is_ok();
                // A failed navigation can be followed by Chromium committing
                // its own error document. Only a fresh navigation may remove
                // the error card and the request bound to its retry button.
                if valid && t.act.error.is_empty() {
                    t.url = url;
                }
                t.act.doc = event.doc;
                t.act.renderer = None;
                t.act.life = Life::Live;
                t.act.activity_seen = false;
                t.act.dark = false;
                t.act.dirty = false;
                t.act.playing = false;
                t.act.streaming = false;
                t.act.pip = false;
                t.act.restricted = false;
                t.act.status = 0;
                t.act.get_document = method == "GET" && valid && t.act.error.is_empty();
                t.act.non_replayable = !valid || !matches!(method.as_str(), "GET" | "");
                t.act.loading = true;
                t.act.loading_since = now();
                self.notify(win, Notice::Browser(event));
                self.changed();
                return;
            }
            "renderer" if event.doc > 0 && event.doc == t.act.doc && event.env == t.environment => {
                if let Ok(pid) = u32::try_from(number(&v["pid"]))
                    && pid > 0
                    && pid != std::process::id()
                {
                    t.act.renderer = Some((pid, Instant::now()))
                }
            }
            "loading" => {
                t.act.loading = flag(&v["loading"]);
                t.act.back = flag(&v["back"]);
                t.act.forward = flag(&v["forward"]);
            }
            "address" => {
                let url = string(&v["url"]);
                if let Ok(url) = navigation::checked_web(&url) {
                    t.url = url;
                } else {
                    t.act.non_replayable = true;
                }
            }
            "title" => {
                t.title = string(&v["title"]);
                self.changed();
                return;
            }
            "loaded" => {
                if event.doc != t.act.doc {
                    return;
                }
                t.act.loading = false;
                t.act.status = number(&v["status"]).min(999) as u16;
                if t.act.error.is_empty()
                    && event.doc != 0
                    && event.doc != t.act.history_doc
                    && t.act.status > 0
                    && t.durable()
                {
                    t.act.history_doc = event.doc;
                    let r = record(t, Kind::History);
                    if !self.b.scope_private(r.scope)
                        && let Err(e) = self.save(0, r)
                    {
                        self.error(win, e)
                    }
                }
                self.notify(win, Notice::Browser(event));
                self.changed();
                return;
            }
            "crashed" => {
                t.act.retry_url = None;
                t.act.life = Life::Failed;
                t.act.doc = 0;
                t.act.loading = false;
                t.act.error = "网页进程已退出，请重新加载".into();
            }
            "error" => {
                let msg = string(&v["message"]);
                if v.get("code").is_some() || t.act.life == Life::Opening {
                    // The engine observes redirects and the method at the failure.
                    // An explicit veto takes precedence over our earlier GET.
                    if v.get("retry_get").and_then(|v| v.as_bool()) == Some(false) {
                        t.act.pending_get = false;
                    }
                    t.act.retry_url = if t.act.pending_get {
                        navigation::checked_web(&string(&v["url"])).ok()
                    } else {
                        None
                    };
                    t.act.error = msg.clone();
                    t.act.loading = false;
                    if t.act.life == Life::Opening {
                        t.act.life = Life::Failed
                    }
                }
                if self.views.get(&id).is_some_and(|v| v.viewport.visible) {
                    self.error(win, msg)
                }
            }
            "stream" => {
                t.act.streaming = flag(&v["video"]) || flag(&v["audio"]);
            }
            "activity" => {
                if event.doc != t.act.doc {
                    return;
                }
                let old = (t.act.playing, t.act.dirty, t.act.muted, t.act.pip);
                t.act.activity_seen = true;
                t.act.pip = flag(&v["pip"]);
                t.act.dirty = flag(&v["dirty"]);
                t.act.playing = flag(&v["playing"]);
                t.act.muted = flag(&v["muted"]);
                let y = number(&v["scroll"]).min(i32::MAX as u64) as i32;
                if t.act.resume_scroll.is_none() && (t.scroll - y).unsigned_abs() > 12 {
                    t.scroll = y;
                    self.dirty_since.get_or_insert_with(Instant::now);
                }
                if old == (t.act.playing, t.act.dirty, t.act.muted, t.act.pip) {
                    return;
                }
            }
            "download" => {
                let key = (id, number(&v["id"]));
                if matches!(
                    v["status"].as_str(),
                    Some("active" | "running" | "in_progress" | "paused")
                ) {
                    self.live_transfers.insert(key);
                } else {
                    self.live_transfers.remove(&key);
                }
                t.act.transferring = self.live_transfers.iter().any(|(owner, _)| *owner == id);
            }
            "focus" | "shortcut" | "take_focus" | "fullscreen" | "permission"
            | "permission_done" | "found" | "takeover" | "granted" | "context" | "peek"
            | "little" | "side_page" | "super_drag" | "peek_escape" | "excerpt" | "translate"
            | "gesture" | "gestures" => self.notify(win, Notice::Browser(event)),
            _ => return,
        }
        self.repaint()
    }
}
