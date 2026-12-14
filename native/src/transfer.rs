//! Transfer and migration share the native anchoring, hit-testing and keyboard
//! path with other tools. Pages hold local selections; jobs belong to Core.
mod claims;
mod jobs;
mod layout;
mod local;
mod markdown;
pub use markdown::markdown;
mod migration;
mod policy;
mod resources;
mod summary;

use crate::{
    model::{Fallible, Id},
    panel::{Panel, Tone},
    prefs::Tool,
    runtime::{Core, number},
    shell::{Cx, Shell},
    storage::{Response, Update},
    ui::{Field, Intent, Layer},
};
use gpui::{self as g, Window};
pub use jobs::{DownloadAction, DownloadPage};
use jobs::{Jobs, Native};
pub use local::{LocalAction, LocalPage};
use migration::Migration;
pub use migration::{ImportAction, ImportPage};
pub use policy::{PolicyAction, PolicyPage, manage};
use resources::Sniff;
pub use resources::{ResourceAction, ResourcePage};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
pub use summary::Summary;
use zhi_data::{
    Scope, Store,
    downloads::{Job, Queue, Resources, Route},
};
use zhi_intelligence::Target;

pub fn hint(id: u8) -> &'static str {
    match id {
        1 => "公开的 HTTP 或 HTTPS 链接",
        2 => "保存文件名",
        3 => "本地保存目录",
        4 => "搜索文件名、网址或类型",
        5 => "4.0 资料副本目录或 Arc Markdown",
        6 => "新文件或空目录",
        7 => "仅用于这次加密或解密",
        8 => "外部下载程序的完整路径",
        9 => "全局限速 · KiB/s，0 不限",
        10 => "可选的 SHA-256 校验值",
        11 => "备份文件路径",
        12 => "搜索标题、网址、空间或文件夹",
        13 => "最小体积 · KiB",
        14 => "格式，例如 pdf 或 mp4",
        15 => "目标工作区名称",
        16 => "重新定位到本机文件",
        17 => "每个任务限速 · KiB/s，0 不限",
        18 => "搜索资源网址或内容类型",
        19 => "选中资源的保存目录",
        20 => "确切域名或 IP 地址，不含协议、端口和路径",
        21 => "保留提醒天数，0 关闭",
        22 => "历史文字容量 · KiB，0 不限",
        23 => "只读取本次选择的本机文件",
        24 => "页码，留空表示全部",
        25 => "新 Markdown 文件的完整路径，以 .md 结尾",
        26 => "本次选择的本机文件路径",
        27 => "可选，独立来源的 SHA-256",
        _ => "输入内容",
    }
}

pub struct Transfers {
    locked: bool,
    queue: Option<Queue>,
    blocks: claims::TabBlocks,
    error: String,
    resources: Resources,
    sources: HashSet<(Scope, Id, Id)>,
    owners: HashSet<Scope>,
    jobs: HashMap<Scope, Vec<Job>>,
    seen: HashMap<Scope, u64>,
    native: VecDeque<Native>,
    next_native: u64,
    tick: Instant,
    resource_dirty: bool,
    concurrency: usize,
    rate: u64,
}
impl Transfers {
    pub fn new(root: &Path) -> Fallible<Self> {
        let (queue, error) = match Queue::open(root) {
            Ok(q) => (Some(q), String::new()),
            Err(e) => (None, e.to_string()),
        };
        let owners = queue
            .as_ref()
            .and_then(|q| q.owners().ok())
            .unwrap_or_default();
        Ok(Self {
            locked: false,
            queue,
            blocks: claims::TabBlocks::default(),
            error,
            resources: Resources::default(),
            sources: HashSet::new(),
            owners,
            jobs: HashMap::new(),
            seen: HashMap::new(),
            native: VecDeque::new(),
            next_native: 1,
            tick: Instant::now(),
            resource_dirty: false,
            concurrency: 3,
            rate: 0,
        })
    }
    fn queue(&self) -> Fallible<&Queue> {
        self.queue.as_ref().ok_or_else(|| self.error.clone())
    }
    pub fn summary(&self, scope: Scope) -> (usize, usize, usize) {
        use zhi_data::downloads::Phase;
        let mut pending = 0;
        let mut waiting = 0;
        let mut done = 0;
        for p in self.jobs(scope).iter().map(|j| j.phase).chain(
            self.native
                .iter()
                .filter(|j| j.scope == scope)
                .map(|j| j.phase),
        ) {
            match p {
                Phase::Queued | Phase::Running | Phase::Verifying => pending += 1,
                Phase::Paused | Phase::Failed | Phase::Changed => waiting += 1,
                Phase::Completed => done += 1,
                Phase::Cancelled => {}
            }
        }
        (pending, waiting, done)
    }
    pub(crate) fn agent_phase(&self, target: Target, id: u64) -> &'static str {
        use zhi_data::downloads::Phase;
        let scope = Scope {
            workspace: target.workspace,
            environment: target.environment,
        };
        let Some(j) = self.jobs(scope).iter().find(|j| {
            j.scope == scope && j.id == id && j.tab == target.tab && j.document == target.document
        }) else {
            return "unknown";
        };
        match j.phase {
            Phase::Queued => "queued",
            Phase::Running => "running",
            Phase::Paused => "paused",
            Phase::Verifying => "verifying",
            Phase::Completed => "completed",
            Phase::Failed => "failed",
            Phase::Changed => "changed",
            Phase::Cancelled => "cancelled",
        }
    }
    fn jobs(&self, scope: Scope) -> &[Job] {
        self.jobs.get(&scope).map(Vec::as_slice).unwrap_or_default()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Home,
    Downloads(DownloadPage),
    Sniff(ResourcePage),
    Import(ImportPage),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choose {
    Directory,
    File,
    SaveArchive,
    SaveRecords,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransferAction {
    Manage,
    PickMarkdown(Id, Id),
    SaveMarkdown(Id, Id),
    Back,
    Refresh,
    Pick(u8, Choose),
    Page(Page),
    Download(DownloadAction),
    Resource(ResourceAction),
    Import(ImportAction),
}
#[derive(Default)]
struct View {
    target: Option<Target>,
    generation: u64,
    page: Page,
    trail: Vec<(Page, f32)>,
    message: Option<(Tone, String)>,
}
#[derive(Default)]
pub struct TransferWindow {
    views: HashMap<Tool, View>,
    jobs: Jobs,
    sniff: Sniff,
    migration: Migration,
    policy: policy::Policy,
    local: local::LocalState,
    pending: Option<(u64, Tool, Target, Page, u64)>,
    archive_picker: Option<(Target, Page, u64)>,
    generation: u64,
}
impl TransferWindow {
    // A dismissed and then reopened panel may have the same target and
    // page. Async pickers, previews and open-file requests belong to the
    // particular panel that initiated them.
    fn advance(&mut self, tool: Tool) {
        if tool == Tool::Downloads {
            self.jobs.clear_files();
        }
        self.generation = self.generation.wrapping_add(1);
        self.views.entry(tool).or_default().generation = self.generation;
    }
    fn stamp(&self, tool: Tool) -> u64 {
        self.views.get(&tool).map_or(0, |v| v.generation)
    }
    fn set(&mut self, tool: Tool, tone: Tone, message: impl Into<String>) {
        self.views.entry(tool).or_default().message = Some((tone, message.into()))
    }
    fn page(&self, tool: Tool) -> Page {
        self.views.get(&tool).map(|v| v.page).unwrap_or_default()
    }
    fn ready(&self, tool: Tool, target: Target) -> bool {
        self.views.get(&tool).and_then(|v| v.target) == Some(target)
    }
}
fn action(a: TransferAction) -> Intent {
    Intent::Transfer(a)
}
fn page(p: Page) -> Intent {
    action(TransferAction::Page(p))
}
fn pick(id: u8, c: Choose) -> Intent {
    action(TransferAction::Pick(id, c))
}
fn field(v: u8) -> Field {
    Field::Transfer(v)
}
fn owner(target: Target) -> Scope {
    Scope {
        workspace: target.workspace,
        environment: target.environment,
    }
}
fn detail(e: impl ToString) -> String {
    e.to_string()
}
fn bytes(size: u64) -> String {
    if size < 1024 {
        return format!("{size} B");
    }
    let (unit, div) = if size >= 1024 * 1024 * 1024 {
        ("GiB", 1024. * 1024. * 1024.)
    } else if size >= 1024 * 1024 {
        ("MiB", 1024. * 1024.)
    } else {
        ("KiB", 1024.)
    };
    format!("{:.1} {unit}", size as f64 / div)
}
fn short(s: &str, n: usize) -> String {
    let mut text = s
        .chars()
        .take(n)
        .collect::<String>()
        .replace(['\n', '\r', '\t'], " ");
    if s.chars().nth(n).is_some() {
        text.push('…')
    }
    text
}
fn parse_kib(text: &str) -> Fallible<u64> {
    if text.trim().is_empty() {
        return Ok(0);
    }
    text.trim()
        .parse::<u64>()
        .ok()
        .and_then(|v| v.checked_mul(1024))
        .ok_or_else(|| "请输入非负整数 KiB".into())
}
fn label_scope(c: &Core, s: Scope) -> String {
    let ws =
        c.b.space(s.workspace)
            .map_or("工作区已移除", |w| w.name.as_str());
    let env =
        c.b.env(s.environment)
            .map_or("环境已移除", |e| e.name.as_str());
    format!("工作区 {ws} · 环境 {env}")
}
fn extension(name: &str) -> String {
    Path::new(name)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

impl Core {
    pub fn transfer_busy(&self) -> usize {
        use zhi_data::downloads::Phase;
        let queued = self
            .transfers
            .queue
            .as_ref()
            .and_then(Queue::pending_count)
            .unwrap_or_else(|| {
                self.transfers
                    .jobs
                    .values()
                    .flatten()
                    .filter(|j| j.phase == Phase::Queued || j.phase.active())
                    .count()
            });
        queued
            + self
                .transfers
                .native
                .iter()
                .filter(|v| v.phase.active())
                .count()
    }

    fn transfer_pause_native(&mut self, locked: bool) -> Vec<String> {
        // Active browser transfers outlive their initiating tab. Each pause is
        // addressed to the original pair. Only callbacks change their status.
        let mut refused = 0;
        let mut awaiting = 0;
        for job in self.transfers.native.iter().filter(|v| v.phase.active()) {
            if !job.has_target() && !locked {
                awaiting += 1;
                continue;
            }
            if self
                .host
                .send(zhi_engine::Command::Download {
                    tab: job.tab,
                    id: job.id,
                    action: if job.has_target() {
                        zhi_engine::DownloadAction::Pause
                    } else {
                        zhi_engine::DownloadAction::Cancel
                    },
                })
                .is_err()
            {
                refused += 1;
            }
        }
        let mut errors = Vec::new();
        if awaiting > 0 {
            errors.push(format!(
                "{awaiting} 项网页下载等待选择位置，请在系统保存对话框取消。"
            ));
        }
        if refused > 0 {
            errors.push(format!(
                "{refused} 项网页下载未能接收暂停请求，请核对状态。"
            ));
        }
        errors
    }
    pub fn transfer_lock(&mut self, keep: bool) -> HashSet<Id> {
        self.transfers.locked = true;
        let b = &self.b;
        let mut errors = Vec::new();
        let approved = match &self.transfers.queue {
            Some(queue) => queue
                .session_lock(|job, route| {
                    keep && !b.scope_private(job.scope)
                        && b.tab(job.tab)
                            .is_none_or(|t| t.transient.is_none() && t.scope() == job.scope)
                        && b.env(job.scope.environment).is_some_and(|e| {
                            e.ready()
                                && !e.private
                                && e.revision == job.revision
                                && e.binding.temporary_until == 0
                                && match route {
                                    Route::Direct => e.proxy.is_empty(),
                                    Route::Proxy(address) => {
                                        !address.is_empty() && *address == e.proxy
                                    }
                                    Route::Blocked => false,
                                }
                        })
                })
                .unwrap_or_else(|e| {
                    errors.push(format!("已暂停队列，无法保存状态。{e}"));
                    HashSet::new()
                }),
            None => HashSet::new(),
        };
        errors.extend(self.transfer_pause_native(true));
        if !errors.is_empty() {
            self.transfers.error = errors.join(" ");
        }
        self.transfers.resource_dirty = true;
        approved
    }
    pub fn transfer_unlock(&mut self) {
        if let Some(q) = &self.transfers.queue
            && let Err(e) = q.session_unlock()
        {
            self.transfers.error = format!("已撤销旧线路，无法保存下载暂停状态。{e}");
        }
        self.transfers.locked = false;
        self.transfers.resource_dirty = true;
    }
    pub fn transfer_pause_all(&mut self) {
        let mut errors = self.transfer_pause_native(false);
        if let Some(q) = &self.transfers.queue
            && let Err(e) = q.pause_all()
        {
            errors.push(format!("队列暂停状态保存失败，请检查磁盘与当前任务。{e}"));
        }
        if !errors.is_empty() {
            self.transfers.error = errors.join(" ");
        }
        self.transfers.resource_dirty = true;
        self.update_download_blocks();
        self.repaint();
    }

    pub fn transfer_route(&mut self, env: u64) {
        let Some(q) = &self.transfers.queue else {
            return;
        };
        let (revision, policy) = match self.b.env(env) {
            Some(e) => {
                let policy = if e.private || !e.ready() {
                    Route::Blocked
                } else if e.proxy.is_empty() {
                    Route::Direct
                } else {
                    Route::Proxy(e.proxy.clone())
                };
                (e.revision, policy)
            }
            None => (u64::MAX, Route::Blocked),
        };
        if let Err(e) = q.bind(env, revision, policy) {
            self.transfers.error = e.to_string()
        } else {
            self.transfers.error.clear()
        }
    }
    pub fn transfer_event(&mut self, e: &zhi_engine::Event) {
        if e.kind == "download" {
            self.native_event(e);
            return;
        }
        let Some(t) = self
            .b
            .tab(e.tab)
            .filter(|t| t.environment == e.env && t.act.doc == e.doc)
        else {
            return;
        };
        if e.kind == "protection" && e.doc != 0 && t.transient.is_none() && !self.b.private(t.id) {
            let restricted = e.data["restricted"].as_bool().unwrap_or(true);
            self.transfers
                .resources
                .protect(t.scope(), t.id, e.doc, restricted);
            self.transfers.resource_dirty = true;
            return;
        }
        if e.kind == "resource"
            && !t.act.restricted
            && !self.transfers.locked
            && t.transient.is_none()
            && self
                .transfers
                .resources
                .observe(t.scope(), t.id, e.doc, &e.data, self.b.private(t.id))
                .unwrap_or_default()
        {
            self.transfers.resource_dirty = true
        }
    }
    pub fn transfer_poll(&mut self) {
        if self.transfers.tick.elapsed() < Duration::from_millis(250) {
            return;
        }
        self.transfers.tick = Instant::now();
        let mut repaint = std::mem::take(&mut self.transfers.resource_dirty);
        // Resource-heavy pages can have thousands of entries, and most
        // restored tabs are inactive. Scan the tab list only once per tick.
        let sources = &mut self.transfers.sources;
        sources.clear();
        if self.transfers.resources.tracking() {
            sources.extend(
                self.b
                    .tabs
                    .iter()
                    .filter(|t| {
                        t.live() && t.transient.is_none() && !self.b.scope_private(t.scope())
                    })
                    .map(|t| (t.scope(), t.id, t.act.doc)),
            );
            self.transfers
                .resources
                .retain_documents(|s, t, d| sources.contains(&(s, t, d)));
        }
        self.transfers
            .native
            .retain(|r| !self.b.scope_private(r.scope));
        let mut notices = HashSet::new();
        if let Some(queue) = &self.transfers.queue {
            let revoked = self
                .transfers
                .owners
                .iter()
                .copied()
                .filter(|s| self.b.scope_private(*s))
                .collect::<Vec<_>>();
            for scope in revoked {
                if let Err(e) = queue.set_scope_accessible(scope, false) {
                    self.transfers.error = e.to_string();
                }
                self.transfers.owners.remove(&scope);
                self.transfers.jobs.remove(&scope);
                self.transfers.seen.remove(&scope);
                repaint = true;
            }
            for scope in self.transfers.owners.iter().copied() {
                let seen = self.transfers.seen.get(&scope).copied().unwrap_or_default();
                let rows = self.transfers.jobs.entry(scope).or_default();
                if let Some(delta) = queue.refresh(scope, seen, rows) {
                    self.transfers.seen.insert(scope, delta.stamp);
                    repaint |= delta.changed;
                    if !self.transfers.locked
                        && seen != 0
                        && let Some(ws) = self.b.space(scope.workspace)
                    {
                        for (_, name) in delta.completed {
                            let (_, done) = self.lab_download_rule(scope, &extension(&name));
                            let text = match done.as_deref() {
                                Some("notify") => "下载已完成",
                                Some("reveal") => "下载已完成，可在下载详情中定位文件",
                                _ => continue,
                            };
                            notices.insert((ws.window, text));
                        }
                    }
                }
            }
        }
        self.update_download_blocks();
        for (window, note) in notices {
            self.notify(window, crate::runtime::Notice::Message(note.into()))
        }
        if repaint {
            self.repaint()
        }
    }
    pub fn transfer_stop(&mut self) {
        self.transfers.queue.take();
    }
}

impl Shell {
    fn transfer_owner_intact(&self, c: &Core, tool: Tool, target: Target) -> bool {
        if c.b.scope_private(owner(target)) {
            return false;
        }
        if self.permits_target(c, target) {
            return true;
        }
        // Completed tasks and existing CEF downloads outlive the initiating
        // document. A detached or reassigned window has no fallback.
        tool == Tool::Downloads
            && self.ws == target.workspace
            && c.b
                .space(target.workspace)
                .is_some_and(|s| s.window == self.id)
            && match c.b.tab(target.tab) {
                Some(t) => t.scope() == owner(target) && t.transient.is_none(),
                None => {
                    c.b.space(target.workspace)
                        .is_some_and(|s| s.environment == target.environment)
                }
            }
    }
    fn reset_transfer_scroll(&mut self, tool: Tool, scroll: f32) {
        if let Some(l) = self
            .stack
            .last_mut()
            .filter(|l| l.what.tool() == Some(tool))
        {
            l.scroll = scroll
        } else if let Some((_, l)) = self
            .dock
            .as_mut()
            .filter(|(_, l)| l.what.tool() == Some(tool))
        {
            l.scroll = scroll
        }
        self.keyboard = None;
        self.ui_dirty = true;
    }
    fn enter_transfer(&mut self, tool: Tool, page: Page) {
        let scroll = self
            .visible_layer()
            .filter(|l| l.what.tool() == Some(tool))
            .map_or(0., |l| l.scroll);
        let view = self.transfer_ui.views.entry(tool).or_default();
        if page == view.page {
            return;
        }
        if page == Page::Home {
            view.trail.clear()
        } else {
            view.trail.push((view.page, scroll))
        }
        view.page = page;
        view.message = None;
        self.transfer_ui.advance(tool);
        self.reset_transfer_scroll(tool, 0.);
    }
    fn leave_transfer(&mut self, tool: Tool) -> bool {
        let view = self.transfer_ui.views.entry(tool).or_default();
        let Some((prior, scroll)) = view.trail.pop() else {
            return false;
        };
        view.page = prior;
        view.message = None;
        self.transfer_ui.advance(tool);
        self.reset_transfer_scroll(tool, scroll);
        true
    }
    pub fn transfer_back(&mut self, _c: &mut Core, w: &mut Window, cx: &mut Cx) -> bool {
        let Some(tool) = self.visible_layer().and_then(|l| l.what.tool()) else {
            return false;
        };
        self.clear_transfer_password(w, cx);
        let back = self.leave_transfer(tool);
        if tool == Tool::Import && (!back || self.transfer_ui.page(tool) == Page::Home) {
            self.transfer_close(w, cx);
        }
        if back {
            self.for_shell(w, cx)
        } else {
            self.transfer_ui.advance(tool);
        }
        back
    }
    pub fn transfer_close(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.transfer_ui.jobs.pending_file() {
            self.transfer_ui.advance(Tool::Downloads);
        }
        self.clear_transfer_password(w, cx);
        let tool = Tool::Import;
        // A native save dialog briefly deactivates its parent. Only metadata
        // may survive that transition. Extraction still needs a fresh password.
        if self
            .transfer_ui
            .archive_picker
            .is_some_and(|(target, page, stamp)| {
                self.transfer_ui.ready(tool, target)
                    && self.transfer_ui.page(tool) == page
                    && self.transfer_ui.stamp(tool) == stamp
                    && self
                        .transfer_ui
                        .migration
                        .plan
                        .as_ref()
                        .is_none_or(|p| p.archive_scope().is_none())
                    && self
                        .visible_layer()
                        .is_some_and(|l| l.what.tool() == Some(tool) && l.target == target)
            })
        {
            return;
        }
        let reading = self
            .transfer_ui
            .pending
            .is_some_and(|(_, kind, _, page, _)| {
                kind == tool
                    && matches!(page, Page::Import(ImportPage::Inspect | ImportPage::Backup))
            });
        if self.transfer_ui.migration.lock_archive() || reading {
            self.enter_transfer(tool, Page::Home);
            self.transfer_ui.advance(tool);
            if !w.is_window_active()
                && self
                    .visible_layer()
                    .is_some_and(|l| l.what.tool() == Some(tool))
            {
                self.transfer_ui.set(
                    tool,
                    Tone::Subtle,
                    "备份预览已锁定。请重新核对备份并输入口令。",
                );
            }
            if self.edits.contains_key(&field(12)) {
                self.set(field(12), "", w, cx);
            }
        }
    }

    fn clear_transfer_password(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.edits.contains_key(&field(7)) {
            self.set(field(7), String::new(), w, cx)
        }
    }

    pub fn transfer_forget(&mut self, s: Scope) {
        self.transfer_ui.migration.forget_scope(s);
        if self
            .transfer_ui
            .views
            .get(&Tool::Import)
            .and_then(|v| v.target)
            .is_some_and(|t| owner(t) == s)
        {
            self.transfer_ui.policy = policy::Policy::default();
            self.transfer_ui.local = local::LocalState::default();
            self.ui_dirty = true;
        }
    }

    pub fn transfer_open(
        &mut self,
        c: &mut Core,
        l: &Layer,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let tool = l.what.tool().ok_or("找不到工具")?;
        let scope = owner(l.target);
        self.transfer_maintain(c, w, cx);
        if tool == Tool::Downloads
            && self
                .transfer_ui
                .jobs
                .source
                .is_some_and(|(source, _)| source != l.target)
        {
            self.transfer_revoke_source(tool, w, cx);
        }
        if tool == Tool::Import {
            // A new presentation cannot inherit a decrypted list from a
            // previous popup, even on exactly the same page and identity.
            self.transfer_ui.archive_picker = None;
            self.transfer_close(w, cx);
        }
        let new_scope = self
            .transfer_ui
            .views
            .get(&tool)
            .and_then(|v| v.target)
            .is_none_or(|t| owner(t) != scope);
        if !self.transfer_ui.ready(tool, l.target) {
            let previous = self.transfer_ui.views.get(&tool).and_then(|v| v.target);
            if previous.is_some_and(|target| owner(target) == scope) {
                self.transfer_ui.views.insert(tool, View::default());
                match tool {
                    Tool::Import => {
                        self.transfer_ui.migration.reset_authority();
                        self.transfer_ui.policy = policy::Policy::default();
                        self.transfer_ui.local = local::LocalState::default();
                        self.transfer_close(w, cx);
                    }
                    Tool::Downloads => self.transfer_ui.jobs.reset_authority(),
                    _ => {}
                }
            }
            if previous.is_none_or(|target| owner(target) != scope) || tool == Tool::Sniff {
                self.transfer_ui.views.insert(tool, View::default());
                let fields: &[u8] = match tool {
                    Tool::Import => {
                        self.transfer_ui.migration = Migration::default();
                        self.transfer_ui.policy = policy::Policy::default();
                        self.transfer_ui.local = local::LocalState::default();
                        &[5, 6, 7, 11, 12, 15, 20, 21, 22, 23, 24, 26, 27]
                    }
                    Tool::Downloads => {
                        self.transfer_ui.jobs = Jobs::default();
                        &[1, 2, 3, 4, 8, 9, 10, 16, 17]
                    }
                    Tool::Sniff => {
                        self.transfer_ui.sniff = Sniff::default();
                        &[13, 14, 18, 19]
                    }
                    _ => &[],
                };
                for id in fields {
                    if self.edits.contains_key(&field(*id)) {
                        self.set(field(*id), "", w, cx)
                    }
                }
            }
            self.transfer_ui.views.entry(tool).or_default().target = Some(l.target);
        }
        if tool == Tool::Sniff {
            self.transfer_ui.sniff.source =
                resources::access(c, l.target).map(|stamp| (l.target, stamp));
        }
        self.transfer_ui.advance(tool);
        if !c.b.scope_private(scope)
            && !(tool == Tool::Sniff
                && c.b.tab(l.target.tab).is_some_and(|t| t.transient.is_some()))
        {
            c.transfer_route(scope.environment);
            if let Ok(queue) = c.transfers.queue() {
                queue.set_scope_accessible(scope, true).map_err(detail)?;
                if tool == Tool::Downloads && new_scope {
                    match queue.defaults(scope) {
                        Ok(p) => self.transfer_ui.jobs.load_defaults(p),
                        Err(e) => {
                            self.transfer_ui
                                .set(tool, Tone::Warn, format!("未载入下载偏好 · {e}"))
                        }
                    }
                }
            }
            c.transfers.owners.insert(scope);
            if !c.transfers.seen.contains_key(&scope)
                && let Ok(q) = c.transfers.queue()
                && let Some((stamp, rows)) = q.snapshot(scope, 0)
            {
                c.transfers.seen.insert(scope, stamp);
                c.transfers.jobs.insert(scope, rows);
            }
        }
        Ok(())
    }

    pub fn transfer_panel(&self, c: &Core, l: &Layer, m: &mut Panel, cx: &Cx, t: Tool) {
        let scope = owner(l.target);
        m.title = t.label().into();
        if c.b.scope_private(scope) {
            m.explain(
                "无痕页面不采集资源，也不写入任务和导入记录。主动保存的文件会留在磁盘。",
                Tone::Subtle,
            );
            return;
        }
        if c.b
            .tab(l.target.tab)
            .is_some_and(|page| page.transient.is_some())
        {
            if t == Tool::Sniff {
                m.explain(
                    "临时查阅页不采集资源。转为普通标签后可重新加载并查看。",
                    Tone::Subtle,
                );
                return;
            }
            m.explain(
                "这是临时查阅页。主动保存会保留文件，操作记录归当前工作区和环境。",
                Tone::Subtle,
            );
        }
        if !self.transfer_ui.ready(t, l.target) || !self.transfer_owner_intact(c, t, l.target) {
            m.status("原面板已失效，请重新打开", Tone::Warn);
            return;
        }
        if self.transfer_ui.stale_source(c, t) {
            m.explain(resources::UNAVAILABLE, Tone::Warn);
            return;
        }
        let view = &self.transfer_ui.views[&t];
        if view.page != Page::Home {
            m.key("‹  返回", action(TransferAction::Back))
        }
        if view.page != Page::Import(ImportPage::Policy(PolicyPage::Home)) {
            self.transfer_receipt(t, scope, m);
        }
        if !c.transfers.error.is_empty() && t != Tool::Import {
            m.explain(c.transfers.error.clone(), Tone::Warn)
        }
        if t != Tool::Import
            && let Some(note) = c.transfers.blocks.warning(scope)
        {
            m.explain(note, Tone::Warn)
        }
        match t {
            Tool::Downloads => self.download_panel(c, l, m, cx, view.page),
            Tool::Sniff => self.sniff_panel(c, l, m, cx, view.page),
            Tool::Import => self.migration_panel(c, l, m, cx, view.page),
            _ => {}
        }
    }

    fn transfer_receipt(&self, t: Tool, scope: Scope, m: &mut Panel) {
        if let Some((tone, msg)) = &self.transfer_ui.views[&t].message {
            m.explain(msg, *tone)
        }
        if self
            .transfer_ui
            .pending
            .is_some_and(|(_, tool, target, _, _)| tool == t && owner(target) == scope)
        {
            m.status("正在核对本地资料…", Tone::Accent)
        }
    }

    fn transfer_work(
        &mut self,
        c: &mut Core,
        tool: Tool,
        target: Target,
        run: impl FnOnce(&mut Store) -> Fallible<Update> + Send + 'static,
    ) -> Fallible {
        if self.transfer_ui.pending.is_some() {
            return Err("正在处理上一项，请稍后重试".into());
        }
        let id = c.ticket();
        c.store.run(self.id, id, run)?;
        self.transfer_ui.pending = Some((
            id,
            tool,
            target,
            self.transfer_ui.page(tool),
            self.transfer_ui.stamp(tool),
        ));
        Ok(())
    }

    pub fn transfer_action(
        &mut self,
        c: &mut Core,
        a: TransferAction,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        if c.transfers.locked {
            return Err("系统会话暂停中，恢复后再试".into());
        }
        let l = self.visible_layer().cloned().ok_or("面板已关闭")?;
        if let TransferAction::PickMarkdown(id, v) | TransferAction::SaveMarkdown(id, v) = &a {
            return self.markdown_action(
                c,
                &l,
                (*id, *v),
                matches!(a, TransferAction::SaveMarkdown(..)),
                w,
                cx,
            );
        }
        let tool = l.what.tool().ok_or("面板已切换")?;
        if self.transfer_ui.stale_source(c, tool) {
            self.transfer_revoke_source(tool, w, cx);
            return Err(resources::UNAVAILABLE.into());
        }
        if !self.transfer_owner_intact(c, tool, l.target) || !self.transfer_ui.ready(tool, l.target)
        {
            return Err("来源已失效".into());
        }
        self.transfer_ui.views.entry(tool).or_default().message = None;
        let result = match a {
            TransferAction::PickMarkdown(..) | TransferAction::SaveMarkdown(..) => {
                Err("请重新打开资料".into())
            }
            TransferAction::Back => {
                self.transfer_back(c, w, cx);
                Ok(())
            }
            TransferAction::Refresh => Ok(()),
            TransferAction::Pick(id, kind) => {
                self.pick_transfer(&l, id, kind, w, cx);
                Ok(())
            }
            TransferAction::Page(p) => {
                if tool == Tool::Import && p == Page::Home {
                    self.transfer_close(w, cx);
                } else {
                    self.clear_transfer_password(w, cx);
                }
                self.enter_transfer(tool, p);
                self.for_shell(w, cx);
                Ok(())
            }
            TransferAction::Download(d) if tool == Tool::Downloads => {
                self.download_action(c, &l, d, w, cx)
            }
            TransferAction::Resource(r) if tool == Tool::Sniff => {
                self.sniff_action(c, &l, r, w, cx)
            }
            TransferAction::Import(i) if tool == Tool::Import => {
                self.migration_action(c, &l, i, w, cx)
            }
            _ => Err("来源面板已变化".into()),
        };
        if let Err(message) = result {
            self.transfer_ui.set(tool, Tone::Warn, message);
            self.reset_transfer_scroll(tool, 0.);
        }
        c.transfers.tick = Instant::now() - Duration::from_secs(1);
        c.transfer_poll();
        self.ui_dirty = true;
        Ok(())
    }

    pub fn transfer_waiting(&self, id: u64) -> bool {
        self.transfer_ui
            .pending
            .is_some_and(|(op, _, _, _, _)| op == id)
    }

    pub fn transfer_storage(&mut self, c: &mut Core, r: &Response) -> bool {
        let Some((id, tool, target, page, generation)) = self.transfer_ui.pending else {
            return false;
        };
        if id != r.op || r.window != self.id {
            return false;
        }
        self.transfer_ui.pending = None;
        if tool == Tool::Downloads
            && let Ok(Update::Transfer(result)) = &r.result
            && result["did"] == "started"
            && let (Some(original), Some(job)) =
                (result["proposal"].as_u64(), result["job"].as_u64())
        {
            c.control.agent_enqueued(target, original, job);
        }
        if matches!(tool, Tool::Downloads | Tool::Sniff) {
            c.update_download_blocks();
        }
        if !self.transfer_ui.ready(tool, target) || !self.transfer_owner_intact(c, tool, target) {
            return true;
        }
        if self.transfer_ui.stamp(tool) != generation
            || self.transfer_ui.page(tool) != page
            || self
                .visible_layer()
                .is_none_or(|l| l.what.tool() != Some(tool) || l.target != target)
        {
            // A late reply may report status but cannot reopen a dismissed
            // confirmation page, affect a new selection or apply a layout.
            if let Err(message) = &r.result {
                self.transfer_ui.set(tool, Tone::Warn, message);
            } else {
                self.transfer_ui
                    .set(tool, Tone::Subtle, "上一项处理已结束，请刷新确认结果");
            }
            self.ui_dirty = true;
            c.repaint();
            return true;
        }
        let result = match &r.result {
            Err(e) => Err(e.clone()),
            Ok(Update::Completed(s)) => Ok(s.clone()),
            Ok(update) if tool == Tool::Import => self.migration_result(c, target, update),
            Ok(update) if tool == Tool::Downloads => self.download_result(c, target, update),
            Ok(update) if tool == Tool::Sniff => self.sniff_result(c, target, update),
            _ => Err("无法核对操作结果".into()),
        };
        match result {
            Ok(s) => self.transfer_ui.set(tool, Tone::Good, s),
            Err(e) => {
                self.transfer_ui.set(tool, Tone::Warn, e);
                self.reset_transfer_scroll(tool, 0.);
            }
        }
        self.ui_dirty = true;
        c.repaint();
        true
    }

    fn pick_transfer(
        &mut self,
        layer: &Layer,
        id: u8,
        choose: Choose,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        let Some(tool) = layer.what.tool() else {
            return;
        };
        let target = layer.target;
        let surface = w.window_handle();
        let before = self.text(field(id), cx);
        let page = self.transfer_ui.page(tool);
        let generation = self.transfer_ui.stamp(tool);
        let guard = (target, page, generation);
        if tool == Tool::Import
            && id == 6
            && matches!(
                page,
                Page::Import(
                    ImportPage::Restore
                        | ImportPage::Offline
                        | ImportPage::Extract(_)
                        | ImportPage::ExtractImages(_)
                )
            )
        {
            self.transfer_ui.archive_picker = Some(guard);
        }
        let finish =
            move |this: &mut Self, path: Fallible<Option<PathBuf>>, w: &mut Window, cx: &mut Cx| {
                if this.transfer_ui.archive_picker == Some(guard) {
                    this.transfer_ui.archive_picker = None;
                }
                if !this.transfer_ui.ready(tool, target)
                    || this.transfer_ui.stamp(tool) != generation
                    || !this
                        .shared
                        .try_borrow()
                        .is_ok_and(|c| this.transfer_owner_intact(&c, tool, target))
                    || this.transfer_ui.page(tool) != page
                    || this
                        .visible_layer()
                        .is_none_or(|l| l.what.tool() != Some(tool) || l.target != target)
                    || this.text(field(id), cx) != before
                {
                    return;
                }
                match path {
                    Ok(Some(p)) => this.set(field(id), p.to_string_lossy().into_owned(), w, cx),
                    Ok(None) => {}
                    Err(s) => this.transfer_ui.set(tool, Tone::Warn, s),
                }
                this.ui_dirty = true;
                cx.notify()
            };
        if matches!(choose, Choose::SaveArchive | Choose::SaveRecords) {
            let home = std::env::var_os("USERPROFILE")
                .map(PathBuf::from)
                .unwrap_or_default();
            let name = if choose == Choose::SaveArchive {
                "智浏览器备份.zhibackup"
            } else {
                "智浏览器资料.json"
            };
            let rx = cx.prompt_for_new_path(&home, Some(name));
            cx.spawn_in(w, async move |this, cx| {
                let result = rx.await.map_err(detail).and_then(|v| v.map_err(detail));
                let _ = surface.update(cx, |_, w, cx| {
                    this.update(cx, |s, cx| {
                        s.in_surface(w, cx, |s, w, cx| finish(s, result, w, cx))
                    })
                });
            })
            .detach()
        } else {
            let rx = cx.prompt_for_paths(g::PathPromptOptions {
                files: choose == Choose::File,
                directories: choose == Choose::Directory,
                multiple: false,
                prompt: Some("选择".into()),
            });
            cx.spawn_in(w, async move |this, cx| {
                let result = rx
                    .await
                    .map_err(detail)
                    .and_then(|v| v.map_err(detail))
                    .map(|v| v.and_then(|mut paths| paths.pop()));
                let _ = surface.update(cx, |_, w, cx| {
                    this.update(cx, |s, cx| {
                        s.in_surface(w, cx, |s, w, cx| finish(s, result, w, cx))
                    })
                });
            })
            .detach()
        }
    }
}
