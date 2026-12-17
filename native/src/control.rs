//! All client requests (MCP and CLI) enter the verified local hub. The same
//! immutable target is checked at approval, dispatch, and asynchronous completion.
use crate::{
    model::*,
    panel::{Panel, Tone},
    prefs::Tool,
    runtime::{ActionRef, Core, Purpose, number, record},
    shell::{Cx, Shell},
    storage::{Response, Update},
    ui::{Intent, Layer, Sheet},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use gpui::Window;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Weak, mpsc},
    time::{Duration, Instant},
};
use zhi_data::{Kind, Scope};
use zhi_engine::{Command, Event, PageAction};
use zhi_intelligence::{
    AgentAction, AgentPolicy, Grant, Request, Target, agent_excerpt, agent_link,
};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Here(Target),
    Transfer(Id, Id, Target),
    Reading(Id, [u8; 32]),
    StopReading(Id),
    Batch(Id),
    Destination(Id),
    Duration(Id, u32),
    Scope(Id, u8),
    Settings(Id),
    Separate,
    Preview(Id),
    Records(Id),
    Bookmark(Id),
    ShowInstance(bool),
    Pick(Id, Id, u64),
    Follow(Id),
    Discard(Id),
}
fn option(c: Choice) -> Intent {
    Intent::Lab(crate::lab::LabAction::Agent(c))
}
#[derive(Clone, Copy)]
struct Options {
    policy: AgentPolicy,
    seconds: u32,
    open: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            policy: AgentPolicy::interactive(),
            seconds: 0,
            open: false,
        }
    }
}
impl Options {
    fn length(self, write: bool) -> u32 {
        if self.seconds > 0 {
            self.seconds
        } else if write {
            90
        } else {
            180
        }
    }
}
fn summary(p: AgentPolicy) -> String {
    [
        (p.scroll, "滚动"),
        (p.fill, "填空白文本框"),
        (p.click, "确认点击"),
        (p.note, "确认记笔记"),
        (p.screenshot, "分享已审查截图"),
        (p.material, "分享手选资料"),
        (p.open, "新建后台标签"),
        (p.pair, "并排打开"),
        (p.navigate, "提出导航"),
        (p.download, "提出下载和核对本次进度"),
        (p.markdown, "逐次导出本机 Markdown"),
        (p.classify, "确认当前页的书签分类"),
        (p.organize, "逐项核对标签与工作区整理"),
    ]
    .into_iter()
    .filter_map(|(on, v)| on.then_some(v))
    .collect::<Vec<_>>()
    .join("、")
}

struct Proposal {
    target: Target,
    lease: Id,
    url: String,
    created: Instant,
}
struct ApprovedText {
    record: Id,
    version: u64,
    digest: String,
    text: String,
}
#[derive(Clone, PartialEq, Eq)]
struct ApprovedBookmark {
    record: Id,
    version: u64,
    url: String,
    title: String,
    folder: String,
}
impl ApprovedBookmark {
    fn checked(row: &zhi_data::Record, s: Scope, url: &str) -> Fallible<Self> {
        // These strings are displayed to the owner only. Refuse ambiguous
        // previews rather than trimming paths, control codes or long names.
        let safe = |v: &str| {
            v.chars().count() <= 240
                && !v.chars().any(|c| {
                    c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                })
        };
        if row.scope != s
            || row.kind != Kind::Bookmark
            || row.private
            || row.excluded
            || row.id == 0
            || row.version == 0
            || row.url != url
            || crate::navigation::public_link(url).as_deref() != Some(url)
            || !safe(&row.title)
            || !safe(&row.folder)
            || !safe(url)
        {
            return Err("此页书签不可用于分类，请在书签管理中查看".into());
        }
        Ok(Self {
            record: row.id,
            version: row.version,
            url: row.url.clone(),
            title: row.title.clone(),
            folder: row.folder.clone(),
        })
    }
    fn proof(&self, version: u64, folder: &str) -> [u8; 32] {
        let mut hash = Sha256::new();
        hash.update(self.record.to_be_bytes());
        hash.update(version.to_be_bytes());
        for field in [self.title.as_str(), self.url.as_str(), folder] {
            hash.update((field.len() as u64).to_be_bytes());
            hash.update(field.as_bytes());
        }
        hash.finalize().into()
    }
}
struct BookmarkWrite {
    request: Id,
    target: Target,
    expected: [u8; 32],
}
impl BookmarkWrite {
    fn committed(&self, row: &zhi_data::Record) -> bool {
        ApprovedBookmark::checked(row, local_scope(self.target), &row.url)
            .is_ok_and(|v| v.proof(v.version, &v.folder) == self.expected)
    }
}
enum Review {
    Image {
        source: Weak<[u8]>,
        png: Vec<u8>,
        width: u32,
        height: u32,
        picture: Arc<gpui::RenderImage>,
    },
    Batch(Vec<(Target, String, [u8; 32])>),
    Destination(std::path::PathBuf, String, String, Id),
    Records(Vec<(Id, u64, String)>),
    Text(ApprovedText),
    Bookmark(ApprovedBookmark),
}
struct Inspect {
    target: Target,
    lease: Id,
    send: bool,
    rx: mpsc::Receiver<Fallible<Review>>,
}
fn local_text(row: &zhi_data::Record, s: Scope, version: u64) -> Fallible<ApprovedText> {
    if row.scope != s
        || row.private
        || row.excluded
        || row.id == 0
        || row.version == 0
        || row.version != version
        || !matches!(
            row.kind,
            Kind::Note | Kind::Excerpt | Kind::Bookmark | Kind::History | Kind::Source
        )
    {
        return Err("资料不可用或已变化，请重新选择".into());
    }
    let text = agent_excerpt(if matches!(row.kind, Kind::Note | Kind::Excerpt) {
        &row.body
    } else {
        &row.title
    })?;
    if agent_excerpt(&text)? != text {
        return Err("这份资料需要手动整理后才能交付".into());
    }
    Ok(ApprovedText {
        record: row.id,
        version,
        digest: row.digest(),
        text,
    })
}
fn local_scope(t: Target) -> Scope {
    Scope {
        workspace: t.workspace,
        environment: t.environment,
    }
}
struct Requested {
    grant: Grant,
    started: Instant,
    policy_ticket: Id,
    site_ok: bool,
    renderer_ok: bool,
}
fn page_key(url: &str) -> [u8; 32] {
    Sha256::digest(url.as_bytes()).into()
}

struct DownloadReceipt {
    lease: Id,
    target: Target,
    request: Id,
    job: Option<Id>,
}
impl Control {
    pub(crate) fn agent_enqueued(&mut self, t: Target, original: Id, job: Id) {
        if let Some(p) = self.downloads.get_mut(&t.tab)
            && p.request == original
            && p.target == t
            && p.job.is_none()
            && self
                .confirmed
                .get(&t.tab)
                .is_some_and(|g| g.lease == p.lease && g.target == t)
        {
            p.job = Some(job);
        }
    }
}
fn export_name(r: &Request) -> String {
    let token = Sha256::digest(format!("{}/{}", r.lease, r.id));
    format!("协作记录-{}-{}.md", r.id, &format!("{token:x}")[..12])
}
fn save_text(root: &std::path::Path, name: &str, body: &str) -> Fallible {
    let dir = root.join("Exports");
    zhi_data::check_local(&dir).map_err(|e| e.to_string())?;
    if !dir.try_exists().map_err(|e| e.to_string())? {
        std::fs::create_dir(&dir).map_err(|e| e.to_string())?;
    }
    let mut contents = String::from("# 智浏览器 · 协作记录\n\n");
    for line in body.split('\n') {
        contents.push_str("    ");
        contents.push_str(line);
        contents.push('\n');
    }
    zhi_data::write_local_new(&dir.join(name), contents.as_bytes()).map_err(|e| e.to_string())
}
#[derive(Default)]
pub struct Control {
    requested: HashMap<Id, Requested>,
    confirmed: HashMap<Id, Grant>,
    reading: HashMap<Id, (Instant, VecDeque<(Target, String, [u8; 32])>)>,
    waiting: VecDeque<(Request, Instant)>,
    pub approvals: Vec<(Request, Instant)>,
    writes: HashMap<Id, (Id, Target, String)>,
    bookmark_writes: HashMap<Id, BookmarkWrite>,
    last: Option<(Vec<Id>, usize, usize, usize)>,
    revision: HashMap<Id, u64>,
    original_url: HashMap<Id, [u8; 32]>,
    exports: HashMap<Id, (Id, Target, String)>,
    enqueue: HashMap<Id, (Id, Target, Id)>,
    downloads: HashMap<Id, DownloadReceipt>,
    links: HashMap<Id, Proposal>, // explicitly approved navigation drafts, never auto-run
    inspect: HashMap<Id, Inspect>,
    reviews: HashMap<Id, (Target, Review)>,
    options: HashMap<(Id, Target), Options>,
    pub instance: Option<String>,
    reveal: Option<(Id, Target, Instant)>,
    pub status: String,
    pub refresh: Option<Instant>,
}
impl Control {
    pub fn active(&self, id: Id) -> bool {
        self.confirmed.contains_key(&id) || self.requested.contains_key(&id)
    }
    pub fn count(&self) -> usize {
        self.confirmed.len()
    }
    fn end(&mut self, tab: Id) {
        if self.reveal.is_some_and(|(_, t, _)| t.tab == tab) {
            self.reveal = None;
        }
        self.confirmed.remove(&tab);
        self.reading.remove(&tab);
        self.requested.remove(&tab);
        self.revision.remove(&tab);
        self.original_url.remove(&tab);
        self.options.retain(|(_, t), _| t.tab != tab);
        self.downloads.remove(&tab);
        self.links.retain(|_, v| v.target.tab != tab);
        self.inspect.retain(|_, v| v.target.tab != tab);
        self.reviews.retain(|_, (t, _)| t.tab != tab);
        self.approvals.retain(|(req, _)| req.target.tab != tab);
        self.waiting.retain(|(req, _)| req.target.tab != tab)
    }
    pub fn current_lease(&self, tab: Id) -> Option<u64> {
        self.confirmed
            .get(&tab)
            .or_else(|| self.requested.get(&tab).map(|r| &r.grant))
            .map(|g| g.lease)
    }
}
impl Core {
    pub fn revoke_tab(&mut self, tab: Id) {
        self.hub.revoke(tab);
        if self.control.active(tab) {
            self.control.status = "已取回页面。未完成的操作请查看记录".into();
        }
        self.drop_grant(tab, true)
    }
    fn drop_grant(&mut self, tab: Id, tell: bool) {
        if !self.control.active(tab) {
            return;
        }
        self.control.end(tab);
        if let Some(t) = self.b.tab_mut(tab) {
            if tell {
                let _ = self.host.send(Command::Grant {
                    tab,
                    doc: t.act.doc,
                    lease: 0,
                    ttl_ms: 0,
                    write: false,
                });
            }
            t.act.controlled = false;
        }
        self.repaint()
    }
    pub fn authorize(&mut self, offer: Id, target: Target, write: bool) -> Fallible {
        if !self.life.interactive() {
            return Err("交互已暂停，未授权此页面".into());
        }
        let policy_ticket = self.ticket();
        let t = self.b.resolve(target)?;
        if t.transient.is_some()
            || t.act.restricted
            || self.b.private(t.id)
            || t.internal()
            || t.act.life != Life::Live
            || t.act.doc == 0
            || t.act.loading
            || !t.act.error.is_empty()
            || t.act.non_replayable
            || !self.b.env(t.environment).is_some_and(Environment::ready)
        {
            return Err("只可授权已加载且线路就绪的普通网页".into());
        }
        if self.control.active(t.id) {
            return Err("此页已有授权，请先取回".into());
        }
        let options = self
            .control
            .options
            .get(&(offer, target))
            .copied()
            .unwrap_or_default();
        let policy = if write {
            options.policy
        } else {
            AgentPolicy::default()
        };
        if write && !policy.custom() {
            return Err("没有勾选额外权限，请选择只读".into());
        }
        let revision = self
            .b
            .env(target.environment)
            .ok_or("原环境已关闭")?
            .revision;
        let grant = self
            .hub
            .prepare_grant(offer, target, policy, options.length(write))?;
        let url = t.url.clone();
        let s = t.scope();
        // Start the renderer's takeover guard immediately. No client can
        // use this lease until the independent site check also succeeds.
        if let Err(e) = self.store.run(0, policy_ticket, move |db| {
            let allowed = !url.is_empty() && matches!(db.site_excluded(s, &url), Ok(false));
            Ok(Update::Lab(
                serde_json::json!({"operation":"agent_access","allowed":allowed}),
            ))
        }) {
            self.hub.revoke(t.id);
            return Err(e);
        }
        if let Err(e) = self.host.send(Command::Grant {
            tab: t.id,
            doc: t.act.doc,
            write: grant.write,
            lease: grant.lease,
            ttl_ms: grant.ttl_ms,
        }) {
            self.hub.revoke(t.id);
            return Err(e);
        }
        self.control.requested.insert(
            t.id,
            Requested {
                grant,
                started: Instant::now(),
                policy_ticket,
                site_ok: false,
                renderer_ok: false,
            },
        );
        self.control.revision.insert(t.id, revision);
        self.control.original_url.insert(t.id, page_key(&t.url));
        self.control.options.retain(|(id, _), _| *id != offer);
        self.control.status = "正在核对站点限制与网页授权".into();
        self.repaint();
        Ok(())
    }
    fn finish_authorization(&mut self, tab: Id) {
        let Some(p) = self.control.requested.get(&tab) else {
            return;
        };
        if !p.site_ok || !p.renderer_ok {
            return;
        }
        let g = p.grant;
        if p.started.elapsed() >= Duration::from_secs(4)
            || !self.agent_origin(g.target)
            || self.hub.confirm_grant(g).is_err()
        {
            self.revoke_tab(tab);
            return;
        }
        self.control.requested.remove(&tab);
        self.control.confirmed.insert(tab, g);
        if let Some(t) = self.b.tab_mut(tab) {
            t.act.controlled = true;
        }
        self.control.status = "已确认授权，请核对下方目标与权限".into();
        self.repaint();
    }
    pub fn control_event(&mut self, e: &Event) -> bool {
        let tab = e.tab;
        match e.kind.as_str() {
            "granted" => {
                let lease = number(&e.data["lease"]);
                let Some(p) = self.control.requested.get_mut(&tab) else {
                    return true;
                };
                let g = p.grant;
                if g.lease != lease {
                    return true;
                }
                if e.doc != g.target.document
                    || e.env != g.target.environment
                    || e.data["write"].as_bool() != Some(g.write)
                {
                    self.revoke_tab(tab);
                    return true;
                }
                p.renderer_ok = true;
                self.finish_authorization(tab);
                true
            }
            "takeover" => {
                if self.control.current_lease(tab) != Some(number(&e.data["lease"])) {
                    return true;
                }
                self.hub.revoke(tab);
                self.drop_grant(tab, false);
                self.control.status = "页面已取回，先前授权和排队动作已失效".into();
                false
            }
            "error" if self.control.requested.contains_key(&tab) && e.request == 0 => {
                self.revoke_tab(tab);
                self.control.status = "网页未确认授权，请核对页面、脚本与连接状态".into();
                false
            }
            _ => false,
        }
    }
    pub fn control_storage(&mut self, r: &Response) -> bool {
        if let Some((&tab, p)) = self
            .control
            .requested
            .iter_mut()
            .find(|(_, p)| p.policy_ticket == r.op)
        {
            if r.window == 0
                && matches!(&r.result,Ok(Update::Lab(v)) if v["operation"]=="agent_access"&&v["allowed"]==true)
            {
                p.site_ok = true;
                self.finish_authorization(tab);
            } else {
                self.revoke_tab(tab);
                self.control.status = "网站已排除或站点权限无法核对，未开放给 Agent".into();
                self.repaint();
            }
            return true;
        }
        if let Some((id, t, lease)) = self.control.enqueue.remove(&r.op) {
            let job = match &r.result {
                Ok(Update::Transfer(v)) if r.window == 0 && v["proposal"] == id => {
                    v["job"].as_u64()
                }
                _ => None,
            };
            let live = (self.agent_origin(t) && self.control.current_lease(t.tab) == Some(lease))
                .then_some(t);
            if let Some(job) = job {
                if live.is_some() {
                    self.control.agent_enqueued(t, id, job)
                }
                self.update_download_blocks();
                self.control.status = "已加入下载中心，请在那里查看或取消".into();
            } else {
                self.control.status = "未确认入队，请先查看下载中心".into()
            }
            self.hub.complete(
                id,
                live,
                job.map(|_| serde_json::json!({"ok":true,"state":"queued"}))
                    .ok_or_else(|| "未收到队列回执".into()),
            );
            self.repaint();
            return true;
        }
        if let Some((id, t, file)) = self.control.exports.remove(&r.op) {
            let ok =
                r.window == 0 && matches!(&r.result,Ok(Update::Completed(name)) if name==&file);
            let reply = if ok {
                Ok(serde_json::json!({"ok":true}))
            } else {
                Err("未核实文件写入，请先检查再决定是否重试".to_string())
            };
            let live = self.agent_origin(t).then_some(t);
            self.hub.complete(id, live, reply);
            self.control.status = if ok {
                format!("已核对并写入 Exports/{file}")
            } else {
                format!("未确认写入 Exports/{file}，请核对文件。不会自动重试")
            };
            self.repaint();
            return true;
        }
        if let Some(item) = self.control.bookmark_writes.remove(&r.op) {
            let target = item.target;
            let id = item.request;
            let saved = r.window == 0
                && matches!(&r.result,Ok(Update::Committed{operation,record})
                if *operation==r.op && item.committed(record));
            let result = if saved {
                Ok(serde_json::json!({"ok":true}))
            } else {
                Err("书签已改变或未收到确认".into())
            };
            let live = self.agent_origin(target).then_some(target);
            let delivered = self.hub.complete(id, live, result);
            if saved && !delivered {
                self.hub.reconcile_bookmark(id, target);
            }
            self.control.status = if saved {
                "已更新所选书签的分类，未向客户端交付书签内容".into()
            } else {
                "书签分类未获确认，请核对书签的最新版本。不会自动重试".into()
            };
            self.repaint();
            // A successful commit must also refresh the browser's own
            // bookmark cache and invalidate any old memory index version.
            return !matches!(&r.result, Ok(Update::Committed { .. }));
        }
        let Some((id, target, hash)) = self.control.writes.remove(&r.op) else {
            return false;
        };
        let result = match &r.result {
            Ok(Update::Committed { operation, record })
                if *operation == r.op
                    && record.kind == Kind::Note
                    && record.scope.workspace == target.workspace
                    && record.scope.environment == target.environment
                    && record.document == target.document
                    && record.tab == target.tab
                    && record.digest() == hash
                    && !record.private
                    && !record.excluded
                    && record.id != 0 =>
            {
                Ok(serde_json::json!({"ok":true}))
            }
            Err(e) => Err(e.clone()),
            _ => Err("笔记保存结果待核对".into()),
        };
        let current = self.agent_origin(target).then_some(target);
        let committed = result.is_ok();
        if !self.hub.complete(id, current, result)
            && committed
            && self.hub.reconcile_note(id, target)
        {
            self.control.status = "已核对迟到的笔记保存回执，未重新执行".into();
        }
        self.repaint();
        true
    }
    pub fn control_result(&mut self, req: Id, a: &ActionRef, e: &Event) {
        let current = self.agent_origin(a.target).then_some(a.target);
        let result = if e.env != a.target.environment
            || e.tab != a.target.tab
            || e.doc != a.target.document
            || e.kind == "error"
        {
            Err("原网页已变化、目标不可用或操作被拒绝".to_string())
        } else {
            Ok(e.data.clone())
        };
        let matched = result.is_ok();
        if !self.hub.complete_page(req, current, &e.kind, result)
            && matched
            && self.hub.reconcile_page(req, a.target, &e.kind, &e.data)
        {
            self.control.status = "已核对迟到的网页回执，未重新执行".into();
        }
        self.repaint()
    }
    fn agent_origin(&self, t: Target) -> bool {
        self.life.interactive()
            && !self.b.private(t.tab)
            && self.b.resolve(t).is_ok_and(|page| {
                page.transient.is_none()
                    && !page.act.restricted
                    && self.control.original_url.get(&t.tab) == Some(&page_key(&page.url))
                    && !page.internal()
                    && page.act.life == Life::Live
                    && !page.act.loading
                    && page.act.error.is_empty()
                    && !page.act.non_replayable
            })
            && self.b.env(t.environment).is_some_and(|env| {
                env.ready() && self.control.revision.get(&t.tab) == Some(&env.revision)
            })
    }
    fn agent_pending(&self, id: Id, t: Target) -> Fallible<Request> {
        let request = self
            .control
            .approvals
            .iter()
            .find(|(q, start)| {
                q.id == id && q.target == t && start.elapsed() < Duration::from_secs(60)
            })
            .map(|v| &v.0)
            .ok_or("申请已过期")?;
        if !self.agent_origin(t)
            || self.control.confirmed.get(&t.tab).is_none_or(|g| {
                g.target != t || g.lease != request.lease || g.client != request.client
            })
            || !self.hub.waiting_decision(request)
        {
            return Err("原页、申请方或授权已改变，未继续".into());
        }
        Ok(request.clone())
    }
    fn agent_link_for(&self, r: &Request) -> Fallible<String> {
        let url = self
            .hub
            .link_destination(r)
            .ok_or("该链接引用已失效，请重新观察")?;
        agent_link(&self.b.resolve(r.target)?.url, &url)
            .ok_or_else(|| "链接不属于当前页或可能包含私密参数".into())
    }
    pub(crate) fn agent_sources_changed(&mut self, s: Scope) {
        self.control
            .reviews
            .retain(|_, (t, v)| local_scope(*t) != s || matches!(v, Review::Image { .. }));
        let revoked = self
            .control
            .inspect
            .iter()
            .filter_map(|(&id, p)| (p.send && local_scope(p.target) == s).then_some(id))
            .collect::<Vec<_>>();
        self.control
            .inspect
            .retain(|_, p| local_scope(p.target) != s);
        for id in revoked {
            self.hub
                .complete(id, None, Err("资料变化，本次分享中止".into()));
        }
    }
    fn agent_review_poll(&mut self) {
        let state = &mut self.control;
        state.downloads.retain(|tab, p| {
            state
                .confirmed
                .get(tab)
                .is_some_and(|g| g.lease == p.lease && g.target == p.target)
        });
        state.links.retain(|_, p| {
            p.created.elapsed() < Duration::from_secs(60)
                && state
                    .confirmed
                    .get(&p.target.tab)
                    .is_some_and(|g| g.lease == p.lease && g.target == p.target)
        });
        state.reviews.retain(|id, (t, _)| {
            state
                .approvals
                .iter()
                .any(|(r, _)| r.id == *id && r.target == *t)
        });
        state.inspect.retain(|id, p| {
            p.send
                || state
                    .approvals
                    .iter()
                    .any(|(r, _)| r.id == *id && r.target == p.target)
        });
        let ready = state
            .inspect
            .iter()
            .filter_map(|(&id, task)| match task.rx.try_recv() {
                Ok(v) => Some((id, v)),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some((id, Err("未能完成本次核对".to_owned())))
                }
            })
            .collect::<Vec<_>>();
        for (id, result) in ready {
            let Some(task) = self.control.inspect.remove(&id) else {
                continue;
            };
            let t = task.target;
            let live =
                self.agent_origin(t) && self.control.current_lease(t.tab) == Some(task.lease);
            if task.send {
                let output = match result {
                    Ok(Review::Text(v)) if live => Ok(serde_json::json!({"text":v.text})),
                    _ => Err("资料已变化或不可见".into()),
                };
                let allowed = output.is_ok();
                let sent = self.hub.complete(id, live.then_some(t), output);
                self.control.status = if allowed && sent {
                    "已交付经核对的正文，未包含其他资料".into()
                } else {
                    "资料、连接或授权已变化，未交付".into()
                };
            } else if live && self.agent_pending(id, t).is_ok() {
                match result {
                    Ok(review) => {
                        self.control.reviews.insert(id, (t, review));
                    }
                    Err(e) => self.control.status = e,
                }
            }
            self.repaint();
        }
    }
    fn agent_bookmark(&self, r: &Request) -> Fallible<ApprovedBookmark> {
        let AgentAction::Classify { folder } = &r.action else {
            return Err("未申请书签分类".into());
        };
        let t = self.b.resolve(r.target)?;
        let s = local_scope(r.target);
        let mut rows = self
            .bookmarks
            .get(&s)
            .into_iter()
            .flatten()
            .filter(|row| row.url == t.url);
        let row = rows
            .next()
            .ok_or("未找到与当前页面完全相符的书签。此申请不能新建书签")?;
        if rows.next().is_some() {
            return Err("匹配多个书签，请在书签管理中手动分类".into());
        }
        if row.folder == *folder {
            return Err("已有相同分类，无需移动".into());
        }
        ApprovedBookmark::checked(row, s, &t.url)
    }
    fn agent_classify(&mut self, r: Request, approved: ApprovedBookmark) -> Fallible {
        let AgentAction::Classify { ref folder } = r.action else {
            return Err("未申请书签分类".into());
        };
        let folder = folder.clone();
        let target = r.target;
        let s = local_scope(target);
        let request = r.id;
        let ticket = self.ticket();
        let permit = self.hub.bookmark_permit(&r)?;
        let write = BookmarkWrite {
            request,
            target,
            expected: approved.proof(approved.version + 1, &folder),
        };
        self.hub.dispatch(r, Some(target), |_| {
            self.store.run(0, ticket, move |db| {
                let mut row = db
                    .get(s, approved.record)
                    .map_err(|e| e.to_string())?
                    .ok_or("书签已删除")?;
                if ApprovedBookmark::checked(&row, s, &approved.url)? != approved
                    || db
                        .site_excluded(s, &approved.url)
                        .map_err(|e| e.to_string())?
                {
                    return Err("书签、身份或站点权限已改变，未提交".into());
                }
                row.folder = folder;
                permit.claim()?;
                let record = db.save(&row).map_err(|e| e.to_string())?;
                Ok(Update::Committed {
                    operation: ticket,
                    record,
                })
            })?;
            Ok(None)
        })?;
        self.control.bookmark_writes.insert(ticket, write);
        self.control.status = "正在复核此页书签及其版本".into();
        Ok(())
    }
    fn agent_review_material(
        &mut self,
        r: &Request,
        pick: Option<(Id, u64)>,
        query: String,
    ) -> Fallible {
        if query.len() > 384 {
            return Err("请输入较短的检索词".into());
        }
        let key = r.id;
        let t = r.target;
        let s = local_scope(t);
        if self.control.inspect.contains_key(&key) {
            return Err("正在检查，请稍候".into());
        }
        if let Some((id, version)) = pick
            && !matches!(self.control.reviews.get(&key),Some((target,Review::Records(items)))
                if *target==t && items.iter().any(|(i,v,_)|*i==id&&*v==version))
        {
            return Err("原资料清单已更新".into());
        }
        let op = self.ticket();
        let (tx, rx) = mpsc::channel();
        self.store.run(0, op, move |db| {
            let result = (|| -> Fallible<Review> {
                if let Some((id, version)) = pick {
                    let row = db
                        .get(s, id)
                        .map_err(|e| e.to_string())?
                        .ok_or("该资料已删除")?;
                    if row.id != id || db.site_excluded(s, &row.url).map_err(|e| e.to_string())? {
                        return Err("记录不一致或已被排除".into());
                    }
                    return Ok(Review::Text(local_text(&row, s, version)?));
                }
                let mut choices = vec![];
                for kind in [
                    Kind::Note,
                    Kind::Excerpt,
                    Kind::Bookmark,
                    Kind::History,
                    Kind::Source,
                ] {
                    let rows = db
                        .search(s, Some(kind), query.trim(), 16)
                        .map_err(|e| e.to_string())?;
                    for row in rows {
                        if local_text(&row, s, row.version).is_ok()
                            && matches!(db.site_excluded(s, &row.url), Ok(false))
                        {
                            choices.push((
                                row.id,
                                row.version,
                                format!(
                                    "{} · {}",
                                    match kind {
                                        Kind::Note => "笔记",
                                        Kind::Excerpt => "摘录",
                                        Kind::Bookmark => "书签",
                                        Kind::History => "历史",
                                        _ => "来源",
                                    },
                                    row.title.chars().take(42).collect::<String>()
                                ),
                            ));
                        }
                    }
                }
                Ok(Review::Records(choices))
            })();
            let _ = tx.send(result);
            Ok(Update::Lab(serde_json::Value::Null))
        })?;
        self.control.reviews.remove(&key);
        self.control.inspect.insert(
            key,
            Inspect {
                target: t,
                lease: r.lease,
                send: false,
                rx,
            },
        );
        Ok(())
    }
    fn agent_share_material(&mut self, r: Request, approved: ApprovedText) -> Fallible {
        let key = r.id;
        let target = r.target;
        let lease = r.lease;
        let s = local_scope(target);
        let op = self.ticket();
        let (tx, rx) = mpsc::channel();
        self.hub.dispatch(r, Some(target), |_| {
            self.store.run(0, op, move |db| {
                let result = (|| -> Fallible<Review> {
                    let row = db
                        .get(s, approved.record)
                        .map_err(|e| e.to_string())?
                        .ok_or("资料已删除")?;
                    if db.site_excluded(s, &row.url).map_err(|e| e.to_string())? {
                        return Err("站点已排除，未分享".into());
                    }
                    let fresh = local_text(&row, s, approved.version)?;
                    if fresh.record != approved.record
                        || fresh.digest != approved.digest
                        || fresh.text != approved.text
                    {
                        return Err("资料已变化，未分享".into());
                    }
                    Ok(Review::Text(fresh))
                })();
                let _ = tx.send(result);
                Ok(Update::Lab(serde_json::Value::Null))
            })?;
            Ok(None)
        })?;
        self.control.inspect.insert(
            key,
            Inspect {
                target,
                lease,
                send: true,
                rx,
            },
        );
        Ok(())
    }
    pub fn poll_control(&mut self) {
        if !self.life.interactive() {
            if self.control.instance.is_some() {
                self.stop_control();
            }
            return;
        }
        if self.control.instance.is_none() {
            return;
        }
        if self.control.reveal.is_some_and(|(_, t, at)| {
            at.elapsed() >= Duration::from_secs(30) || self.b.resolve(t).is_err()
        }) {
            self.control.reveal = None;
            self.repaint();
        }
        while let Some(g) = self.hub.take_revoked() {
            if self.control.current_lease(g.target.tab) == Some(g.lease) {
                self.drop_grant(g.target.tab, true);
                self.control.status = "授权已结束。未完成的操作请查看记录".into();
            }
        }
        let expired = self
            .control
            .requested
            .iter()
            .filter(|(_, p)| p.started.elapsed() > Duration::from_secs(4))
            .map(|(id, _)| *id)
            .collect::<Vec<_>>();
        for id in expired {
            self.revoke_tab(id);
            self.control.status = "等待页面确认超时，授权已撤回".into()
        }
        let changed = self
            .control
            .confirmed
            .values()
            .filter(|g| !self.agent_origin(g.target))
            .map(|g| g.target.tab)
            .collect::<Vec<_>>();
        for id in changed {
            self.revoke_tab(id);
        }
        self.control.options.retain(|(offer, target), _| {
            self.hub.is_pending(*offer) && self.b.resolve(*target).is_ok()
        });
        let mut expired = vec![];
        self.control.approvals.retain(|(r, at)| {
            if !self.hub.waiting_decision(r) {
                false
            } else if at.elapsed() > Duration::from_secs(60) {
                expired.push(r.clone());
                false
            } else {
                true
            }
        });
        for r in expired {
            self.hub.deny(r)
        }
        self.agent_review_poll();
        if let Some(req) = self.hub.poll() {
            if req.requires_confirmation() {
                self.notify(
                    self.window_for(req.target.tab),
                    crate::runtime::Notice::Message(
                        "有一项 Agent 操作等待核对。可在授权面板确认或取回".into(),
                    ),
                );
                self.control.approvals.push((req, Instant::now()));
                self.repaint()
            } else {
                self.control.waiting.push_back((req, Instant::now()))
            }
        }
        for _ in 0..self.control.waiting.len().min(12) {
            let (r, start) = self.control.waiting.pop_front().unwrap();
            if self.control.current_lease(r.target.tab) != Some(r.lease)
                || self.b.resolve(r.target).is_err()
            {
                self.hub.deny(r);
                continue;
            }
            let page = matches!(
                r.action,
                AgentAction::Observe
                    | AgentAction::Capture
                    | AgentAction::Click { .. }
                    | AgentAction::Fill { .. }
                    | AgentAction::Scroll { .. }
            );
            if !self.control.confirmed.contains_key(&r.target.tab)
                || page && !self.can_control(r.target.tab) && !self.background_read(&r)
            {
                if start.elapsed() < Duration::from_secs(3) {
                    self.control.waiting.push_back((r, start))
                } else {
                    self.hub.deny(r);
                }
                continue;
            }
            self.dispatch_client(r)
        }
        let status = (
            self.hub
                .pending()
                .into_iter()
                .map(|v| v.offer)
                .collect::<Vec<_>>(),
            self.control.confirmed.len(),
            self.control.approvals.len(),
            self.hub.audit_count(),
        );
        if self.control.last.as_ref() != Some(&status)
            || (!status.0.is_empty() || status.1 > 0)
                && self
                    .control
                    .refresh
                    .is_none_or(|t| t.elapsed().as_secs() >= 1)
        {
            self.control.last = Some(status);
            self.control.refresh = Some(Instant::now());
            self.repaint()
        }
    }
    fn background_read(&self, r: &Request) -> bool {
        matches!(r.action, AgentAction::Capture | AgentAction::Observe)
            && self
                .control
                .reading
                .get(&r.target.tab)
                .is_some_and(|(until, _)| Instant::now() < *until)
            && self
                .control
                .confirmed
                .get(&r.target.tab)
                .is_some_and(|g| !g.write && g.lease == r.lease && g.target == r.target)
            && !self.site_visible(r.target.tab)
            && self.agent_origin(r.target)
    }
    fn advance_reader(&mut self, r: Request) {
        let from = r.target;
        let key = from.tab;
        let client = r.client;
        let lease = r.lease;
        let Some((end, mut pages)) = self.control.reading.remove(&key) else {
            self.hub.deny(r);
            return;
        };
        let Some((next, title, url)) = pages.pop_front() else {
            self.hub.deny(r);
            return;
        };
        let seconds = end.saturating_duration_since(Instant::now()).as_secs() as u32;
        let current = self
            .hub
            .grants()
            .into_iter()
            .find(|g| g.lease == lease && g.target == from && g.client == client && !g.write);
        if seconds == 0
            || current.is_none()
            || !self.agent_origin(from)
            || self.control.active(next.tab)
            || !self.b.resolve(next).is_ok_and(|t| {
                t.display() == title
                    && page_key(&t.url) == url
                    && !t.act.loading
                    && !t.act.restricted
                    && !t.act.controlled
                    && !t.act.non_replayable
                    && t.act.life == Life::Live
                    && !t.protected
                    && t.transient.is_none()
            })
            || self.hub.in_progress(current.unwrap()) != 1
        {
            self.hub.deny(r);
            self.control.status = "阅读清单已暂停，目标变化或有其他任务".into();
            return;
        }
        if self
            .hub
            .dispatch(r, Some(from), |_| {
                Ok(Some(serde_json::json!({"accepted":true})))
            })
            .is_err()
        {
            return;
        }
        let Ok(offer) = self.hub.transfer_offer(client, lease, from, next) else {
            self.control.status = "目标切换未完成，请重新核对".into();
            return;
        };
        self.drop_grant(key, true);
        self.control.options.insert(
            (offer, next),
            Options {
                seconds,
                ..Options::default()
            },
        );
        if let Err(e) = self.authorize(offer, next, false) {
            self.hub.reject(offer);
            self.control.status = e;
            return;
        }
        self.control.reading.insert(next.tab, (end, pages));
        self.repaint()
    }
    fn dispatch_client(&mut self, r: Request) {
        if matches!(r.action, AgentAction::Advance) {
            return self.advance_reader(r);
        }
        let ticket = self.ticket();
        let target = r.target;
        let lease = r.lease;
        let tab = target.tab;
        let window = self.window_for(tab);
        let request_id = r.id;
        let origin = self.b.resolve(target).ok().filter(|t| {
            t.act.controlled && !t.act.restricted && !t.act.loading && t.act.life == Life::Live
        });
        let ready = self.agent_origin(target);
        let current = origin.filter(|_| ready).map(Tab::target);
        let permit = if matches!(r.action, AgentAction::Note { .. }) {
            match self.hub.note_permit(&r) {
                Ok(p) => Some(p),
                Err(_) => {
                    self.hub.deny(r);
                    return;
                }
            }
        } else {
            None
        };
        let background = self.background_read(&r);
        let mut queued = false;
        let mut note = None;
        let dispatched = self.hub.dispatch(r, current, |action| {
            let page_action = match action {
                AgentAction::Advance
                | AgentAction::Tabs
                | AgentAction::Tasks
                | AgentAction::Wait { .. }
                | AgentAction::Screenshot
                | AgentAction::Material
                | AgentAction::Classify { .. }
                | AgentAction::Markdown { .. }
                | AgentAction::DownloadStatus
                | AgentAction::Organize { .. }
                | AgentAction::Open { .. }
                | AgentAction::Pair { .. }
                | AgentAction::Navigate { .. }
                | AgentAction::Download { .. } => return Err("本机请求不能转发给网页".into()),
                AgentAction::Observe | AgentAction::Capture if background => {
                    PageAction::QueueRead {
                        observe: matches!(action, AgentAction::Observe),
                    }
                }
                AgentAction::Observe => PageAction::Observe,
                AgentAction::Capture => PageAction::Capture,
                AgentAction::Click { element } => PageAction::Click {
                    element: element.to_owned(),
                },
                AgentAction::Fill { element, text } => PageAction::Fill {
                    element: element.to_owned(),
                    text: text.to_owned(),
                },
                AgentAction::Scroll { dx, dy } => PageAction::Scroll { dx: *dx, dy: *dy },
                AgentAction::Note { body } => {
                    let mut row = record(origin.ok_or("原页面不可用")?, Kind::Note);
                    let source = row.url.clone();
                    row.url = crate::navigation::public_link(&row.url).unwrap_or_default();
                    row.title = "Agent · 已确认笔记".into();
                    row.body = body.clone();
                    let hash = format!("{:x}", Sha256::digest(body.as_bytes()));
                    let permit = permit.ok_or("笔记的单次授权已失效")?;
                    self.store.run(window, ticket, move |db| {
                        if source.is_empty()
                            || db
                                .site_excluded(row.scope, &source)
                                .map_err(|e| e.to_string())?
                        {
                            return Err("原站点已排除，未写入笔记".into());
                        }
                        permit.claim()?;
                        let record = db.save(&row).map_err(|e| e.to_string())?;
                        Ok(Update::Committed {
                            operation: ticket,
                            record,
                        })
                    })?;
                    note = Some(hash);
                    return Ok(None);
                }
            };
            self.host.send(Command::Page {
                tab,
                doc: target.document,
                request: ticket,
                lease,
                action: page_action,
            })?;
            queued = true;
            Ok(None)
        });
        if dispatched.is_ok() {
            if queued {
                self.track(
                    ticket,
                    ActionRef {
                        window,
                        target,
                        task: Purpose::Agent(request_id),
                        started: Instant::now(),
                    },
                )
            }
            if let Some(hash) = note {
                self.control
                    .writes
                    .insert(ticket, (request_id, target, hash));
            }
        }
    }
    fn decide(&mut self, id: Id, allow: bool, shown: Target) -> Fallible {
        let i = self
            .control
            .approvals
            .iter()
            .position(|v| v.0.id == id && v.0.target == shown)
            .ok_or("请求已过期或已撤销")?;
        let (r, _) = self.control.approvals.remove(i);
        self.control.reviews.remove(&id);
        self.control.inspect.remove(&id);
        if !allow {
            self.hub.deny(r);
            self.repaint();
            return Ok(());
        }
        if r.target != shown
            || !self.agent_origin(shown)
            || self
                .control
                .confirmed
                .get(&shown.tab)
                .is_none_or(|g| g.lease != r.lease || g.target != shown || !g.write)
            || allow
                && matches!(r.action, AgentAction::Click { .. })
                && self.hub.button_label(&r).is_none()
        {
            self.hub.deny(r);
            return Err("此请求不属于当前网页".into());
        }
        if allow {
            self.hub.approve(&r)?;
            self.control.waiting.push_back((r, Instant::now()))
        } else {
            self.hub.deny(r)
        }
        self.repaint();
        Ok(())
    }
    pub fn stop_control(&mut self) {
        let tabs = self.b.tabs.iter().map(|v| v.id).collect::<Vec<_>>();
        for id in tabs {
            self.revoke_tab(id)
        }
        self.hub.stop();
        // A record might already have committed when the user stopped the
        // channel. Retain only the ticket, target and digest for reconciliation.
        let writes = std::mem::take(&mut self.control.writes);
        let bookmark_writes = std::mem::take(&mut self.control.bookmark_writes);
        let exports = std::mem::take(&mut self.control.exports);
        let enqueue = std::mem::take(&mut self.control.enqueue);
        self.control = Control {
            writes,
            bookmark_writes,
            exports,
            enqueue,
            ..Control::default()
        };
        self.repaint()
    }
}

impl Shell {
    fn agent_preview_png(&self, c: &mut Core, r: &Request) -> Fallible {
        let id = r.id;
        let target = r.target;
        if !matches!(r.action, AgentAction::Screenshot) || c.control.inspect.contains_key(&id) {
            return Err("截图申请无效或正在处理".into());
        }
        let selected = self.agent_screen(target)?;
        let (tx, rx) = mpsc::channel();
        c.tasks.spawn_blocking(move || {
            let review = crate::lab::agent_png(&selected).map(|(png, pixels)| {
                let (width, height) = pixels.dimensions();
                Review::Image {
                    source: Arc::downgrade(&selected),
                    png,
                    width,
                    height,
                    picture: crate::paint::raster(pixels),
                }
            });
            let _ = tx.send(review);
        });
        c.control.reviews.remove(&id);
        c.control.inspect.insert(
            id,
            Inspect {
                target,
                lease: r.lease,
                send: false,
                rx,
            },
        );
        Ok(())
    }
    fn agent_local_file(&mut self, c: &mut Core, r: Request, cx: &mut Cx) -> Fallible {
        let id = r.id;
        let t = r.target;
        let file = export_name(&r);
        let phase = if matches!(r.action, AgentAction::DownloadStatus) {
            let slot = c
                .control
                .downloads
                .get(&t.tab)
                .filter(|v| v.target == t && v.lease == r.lease)
                .ok_or("当前授权没有下载草稿")?;
            Some(
                slot.job
                    .map(|j| c.transfers.agent_phase(t, j))
                    .unwrap_or("unconfirmed"),
            )
        } else {
            None
        };
        c.hub.approve(&r)?;
        c.control.approvals.retain(|(q, _)| q.id != id);
        if let AgentAction::Markdown { body } = &r.action {
            let ticket = c.ticket();
            let root = c.root.clone();
            let body = body.clone();
            let name = file.clone();
            let permit = c.hub.markdown_permit(&r)?;
            c.hub.dispatch(r, Some(t), |_| {
                c.store.run(0, ticket, move |_| {
                    permit.claim()?;
                    save_text(&root, &name, &body)?;
                    Ok(Update::Completed(name))
                })?;
                Ok(None)
            })?;
            c.control.exports.insert(ticket, (id, t, file));
            c.control.status = "正在核对写入许可及本机目录".into();
            cx.notify();
            return Ok(());
        }
        let mut message = String::new();
        c.hub.dispatch(r, Some(t), |a| match a {
            AgentAction::DownloadStatus => {
                message = "已分享下载阶段，未提供文件名或路径".into();
                Ok(Some(serde_json::json!({"ok":true,"phase":phase})))
            }
            _ => Err("操作已变更".into()),
        })?;
        c.control.status = message;
        cx.notify();
        Ok(())
    }
    fn reading_order(
        c: &Core,
        target: Target,
    ) -> Fallible<(VecDeque<(Target, String, [u8; 32])>, [u8; 32])> {
        let rows = Self::agent_batch(c, target)?;
        if rows.len() > 8 || !rows.iter().any(|r| r.0 == target) {
            return Err("勾选当前页及最多七个其他页面".into());
        }
        let pages = rows
            .into_iter()
            .filter(|(t, _, _)| *t != target)
            .collect::<VecDeque<_>>();
        for (t, _, _) in &pages {
            let page = c.b.resolve(*t)?;
            if t.document == 0
                || page.act.non_replayable
                || page.act.life != Life::Live
                || !page.act.error.is_empty()
            {
                return Err("请先等待目标网页载入".into());
            }
        }
        let hash = Sha256::digest(serde_json::to_vec(&pages).map_err(|e| e.to_string())?).into();
        Ok((pages, hash))
    }
    fn agent_batch(c: &Core, target: Target) -> Fallible<Vec<(Target, String, [u8; 32])>> {
        let owner = c.b.resolve(target)?;
        let mut snapshot = Vec::new();
        for t in
            c.b.in_space(target.workspace)
                .filter(|t| c.b.selected.contains(&t.id))
        {
            if t.tier != owner.tier
                || t.environment != target.environment
                || t.transient.is_some()
                || t.protected
                || t.act.restricted
                || t.act.loading
                || t.internal()
                || c.b.private(t.id)
                || (t.id != target.tab && c.control.active(t.id))
            {
                return Err("选择同一身份、同一分组的普通未保护标签".into());
            }
            snapshot.push((t.target(), t.display().to_owned(), page_key(&t.url)));
        }
        if !(2..=24).contains(&snapshot.len()) {
            return Err("请先勾选 2 到 24 个标签".into());
        }
        Ok(snapshot)
    }
    fn agent_organize(
        &mut self,
        c: &mut Core,
        r: Request,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let target = r.target;
        let id = r.id;
        let t = c.b.resolve(target)?;
        let AgentAction::Organize { ref task } = r.action else {
            return Err("未知整理请求".into());
        };
        if !c.agent_origin(target)
            || self.ws != target.workspace
            || c.b
                .space(self.ws)
                .is_none_or(|s| s.window != self.id || s.active != target.tab)
        {
            return Err("请回到原窗口的授权页面".into());
        }
        let batch = matches!(task.as_str(), "selected_first" | "selected_last");
        if batch {
            let snapshot = Self::agent_batch(c, target)?;
            if !matches!(c.control.reviews.get(&id),Some((original,Review::Batch(old))) if *original==target && *old==snapshot)
            {
                return Err("标签清单有变化，请重新核对".into());
            }
        }
        let tier = t.tier;
        let review = task == "close_review";
        if review
            && (t.protected
                || t.tier != Tier::Today
                || t.act.dirty
                || t.act.transferring
                || t.act.captures > 0
                || t.act.playing
                || t.act.streaming
                || t.act.pip
                || !t.act.memo_owners.is_empty()
                || c.lab_holds(t.id)
                || c.discarding(t.id))
        {
            return Err("页面仍有工作或已受保护，未申请关闭".into());
        }
        let saved = c
            .bookmarks
            .get(&t.scope())
            .is_some_and(|rows| rows.iter().any(|v| v.scope == t.scope() && v.url == t.url));
        let label = r.action.label();
        c.hub.approve(&r)?;
        c.control.approvals.retain(|(q, _)| q.id != id);
        c.control.reviews.remove(&id);
        let b = &mut c.b;
        c.hub.dispatch(r, Some(target), |action| {
            let AgentAction::Organize { task } = action else {
                return Err("操作已变更".into());
            };
            match task.as_str() {
                "selected_first" | "selected_last" => {
                    let mut slots = b
                        .tabs
                        .iter_mut()
                        .filter(|t| {
                            t.workspace == target.workspace
                                && t.tier == tier
                                && t.environment == target.environment
                                && t.transient.is_none()
                                && !t.protected
                        })
                        .collect::<Vec<_>>();
                    let mut values = slots.iter().map(|v| (**v).clone()).collect::<Vec<_>>();
                    values.sort_by_key(|t| b.selected.contains(&t.id) == (task == "selected_last"));
                    for (slot, value) in slots.drain(..).zip(values) {
                        *slot = value
                    }
                    b.generation += 1;
                }
                "first" | "last" => {
                    let to = {
                        let tab = b.resolve(target)?;
                        let mut candidates = b
                            .in_space(target.workspace)
                            .filter(|p| p.tier == tab.tier && p.environment == target.environment);
                        if task == "first" {
                            candidates.next()
                        } else {
                            candidates.last()
                        }
                        .ok_or("标签组已关闭")?
                        .id
                    };
                    b.reorder(target.tab, to)?;
                }
                "workspace" => {
                    if b.workspaces.len() >= 64 {
                        return Err("已到后台创建上限".into());
                    }
                    let state = (b.active, b.previous, b.selected.clone());
                    let k = b.space_create("独立协作", NewIdentity::Independent, String::new())?;
                    let ws = b.space_mut(k).ok_or("未创建工作区")?;
                    ws.window = self.id;
                    ws.name = format!("独立协作 {k}");
                    (b.active, b.previous, b.selected) = state;
                }
                "bookmarked" => return Ok(Some(serde_json::json!({"ok":true,"saved":saved}))),
                "close_review" => return Ok(None),
                _ => return Err("未允许的整理操作".into()),
            }
            Ok(Some(serde_json::json!({"ok":true})))
        })?;
        if review {
            let button = Intent::Close(target.tab);
            let result = self.show(
                c,
                Sheet::Confirm(crate::ui::Confirm::Close(target.tab)),
                button.clone(),
                self.anchor(&button),
                1,
                w,
                cx,
            );
            let reply = result
                .as_ref()
                .map(|_| serde_json::json!({"ok":true}))
                .map_err(|e| e.to_owned());
            c.hub.complete(id, Some(target), reply);
            result?;
        }
        c.control.status = format!("已核对 · {label}");
        c.changed();
        cx.notify();
        Ok(())
    }
    fn agent_confirm_extra(
        &mut self,
        c: &mut Core,
        r: Request,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let id = r.id;
        let target = r.target;
        let lease = r.lease;
        let approved = c
            .control
            .reviews
            .get(&id)
            .filter(|(t, _)| *t == target)
            .map(|(_, v)| v);
        let link = if r.action.link().is_some() {
            Some(c.agent_link_for(&r)?)
        } else {
            None
        };
        if let Some(url) = &link {
            let tab = c.b.resolve(target)?;
            let space = c.b.space(target.workspace).ok_or("原工作区已关闭")?;
            if space.window != self.id {
                return Err("请在原窗口核对链接".into());
            }
            if matches!(
                r.action,
                AgentAction::Open { .. } | AgentAction::Pair { .. }
            ) && c
                .b
                .in_space(target.workspace)
                .any(|t| t.environment == target.environment && t.url == *url)
            {
                return Err("该页面已打开，未重复创建标签".into());
            }
            if matches!(r.action, AgentAction::Pair { .. })
                && (!space.split.is_empty() || space.active != target.tab)
            {
                return Err("请保留原有分屏，回到单一目标页后再申请配对".into());
            }
            if matches!(r.action, AgentAction::Navigate { .. })
                && (tab.act.dirty
                    || tab.act.non_replayable
                    || c.control.links.values().any(|p| p.target == target))
            {
                return Err("原页仍有未处理内容或导航草稿，未替换".into());
            }
        } else {
            match (&r.action, approved) {
                (AgentAction::Material, Some(Review::Text(_))) => {}
                (AgentAction::Classify { .. }, Some(Review::Bookmark(bookmark))) => {
                    if c.agent_bookmark(&r)? != *bookmark {
                        return Err("书签已变化，请重新查阅并核对".into());
                    }
                }
                (AgentAction::Screenshot, Some(Review::Image { source, .. })) => {
                    let now = self.agent_screen(target)?;
                    if !source
                        .upgrade()
                        .is_some_and(|original| Arc::ptr_eq(&original, &now))
                    {
                        return Err("已选截图发生变化，请再次预览".into());
                    }
                }
                _ => return Err("请先核对单独分享的实际内容".into()),
            }
        }
        if let (
            AgentAction::Download { .. },
            Some(Review::Destination(dir, name, src, rev)),
            Some(url),
        ) = (&r.action, approved, &link)
        {
            let (plan, revision, q) = c.agent_download_plan(target, id, url)?;
            if dir != &plan.directory || name != &plan.name || src != url || *rev != revision {
                return Err("下载目标或线路已变，请重新核对".into());
            }
            let ticket = c.ticket();
            c.hub.approve(&r)?;
            c.control.approvals.retain(|(q, _)| q.id != id);
            c.control.reviews.remove(&id);
            let permit = c.hub.download_permit(&r)?;
            c.hub.dispatch(r, Some(target), |_| {
                c.store.run(0, ticket, move |_| {
                    permit.claim()?;
                    let jobs = q
                        .enqueue_approved(vec![plan], Some(revision))
                        .map_err(|e| e.to_string())?;
                    let job = jobs.first().ok_or("未确认下载任务")?;
                    Ok(Update::Transfer(
                        serde_json::json!({"job":job,"proposal":id}),
                    ))
                })?;
                Ok(None)
            })?;
            c.control.downloads.insert(
                target.tab,
                DownloadReceipt {
                    request: id,
                    lease,
                    target,
                    job: None,
                },
            );
            c.control.enqueue.insert(ticket, (id, target, lease));
            c.control.status = "正在向内置下载队列提交一次请求".into();
            c.repaint();
            return Ok(());
        }
        c.hub.approve(&r)?;
        c.control.approvals.retain(|(q, _)| q.id != id);
        let shown = c.control.reviews.remove(&id).map(|(_, v)| v);
        if let Some(url) = link {
            match r.action {
                AgentAction::Open { .. } | AgentAction::Pair { .. } => {
                    let pair = matches!(r.action, AgentAction::Pair { .. });
                    c.hub.dispatch(r, Some(target), |_| {
                        let new =
                            c.b.open(target.workspace, &url, Some(target.tab), false, false)?;
                        if pair
                            && let Err(e) = c.b.pair(target.workspace, vec![target.tab, new], false)
                        {
                            let _ = c.b.close(new, false);
                            return Err(e);
                        }
                        let state = if pair {
                            "created_pair"
                        } else {
                            "created_background_tab"
                        };
                        Ok(Some(serde_json::json!({"ok":true,"state":state})))
                    })?;
                    c.control.status = if pair {
                        "已配对。新页未获得任何客户端授权".into()
                    } else {
                        "已建后台标签，未授予新页访问权".into()
                    };
                    c.changed();
                }
                AgentAction::Navigate { .. } => {
                    c.hub.dispatch(r, Some(target), |_| {
                        c.control.links.insert(
                            id,
                            Proposal {
                                target,
                                lease,
                                url,
                                created: Instant::now(),
                            },
                        );
                        Ok(Some(
                            serde_json::json!({"ok":true,"state":"navigation_draft_only"}),
                        ))
                    })?;
                    c.control.status = "已准备导航草稿，尚未访问。前往时会取回本页".into();
                }
                AgentAction::Download { .. } => {
                    // Only the ordinary browser draft is opened. The client
                    // never owns the confirmation or destination controls.
                    c.hub.dispatch(r, Some(target), |_| Ok(None))?;
                    let result = self.transfer_draft(c, id, target, &url, w, cx);
                    if result.is_ok() {
                        c.control.downloads.insert(
                            target.tab,
                            DownloadReceipt {
                                request: id,
                                lease,
                                target,
                                job: None,
                            },
                        );
                    }
                    let reply = result
                        .as_ref()
                        .map(|_| serde_json::json!({"ok":true,"state":"download_draft_only"}))
                        .map_err(|e| e.to_owned());
                    let live = c.agent_origin(target).then_some(target);
                    c.hub.complete(id, live, reply);
                    result?;
                }
                _ => unreachable!(),
            }
        } else if let Some(Review::Image { png, .. }) = shown {
            let encoded = STANDARD.encode(png);
            c.hub.dispatch(r, Some(target), |_| {
                Ok(Some(serde_json::json!({"png":encoded})))
            })?;
            c.control.status = "本次只交付了核对过的截图。其他页面未授权".into();
        } else if let Some(Review::Text(text)) = shown {
            c.agent_share_material(r, text)?;
            c.control.status = "正在复核原始资料，变更后不交付".into();
        } else if let Some(Review::Bookmark(bookmark)) = shown {
            c.agent_classify(r, bookmark)?;
        }
        c.repaint();
        cx.notify();
        Ok(())
    }
    pub fn agent_choice(
        &mut self,
        c: &mut Core,
        a: Choice,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        if !c.life.interactive() {
            return Err("交互已暂停，请恢复后重新核对授权".into());
        }
        let anchor = option(a);
        let bounds = self.anchor(&anchor);
        let layer = self.pop().cloned().ok_or("请回到原授权面板")?;
        if let Choice::Here(target) = a {
            let tab = c.b.resolve(target)?;
            if tab.transient.is_some()
                || tab.act.restricted
                || c.b.private(tab.id)
                || tab.internal()
                || !matches!(layer.what, Sheet::Tab(id) if id==target.tab)
                    && !matches!(
                        layer.what,
                        Sheet::Tool(Tool::Tasks | Tool::Ai | Tool::Agent | Tool::Tabs)
                    )
                || tab.workspace != self.ws
                || c.b.space(self.ws).is_none_or(|s| s.window != self.id)
            {
                return Err("仅可在本窗口核对原标签的授权".into());
            }
            if self
                .dock
                .as_ref()
                .is_some_and(|(_, l)| l.what.tool() == Some(Tool::Agent) && l.target != target)
            {
                return Err("已停靠的授权面板属于另一页，请先收回".into());
            }
            if self.context_tab(&c.b).is_none_or(|t| t.target() != target) {
                c.b.focus_in(self.ws, target.tab)?;
                c.changed();
            }
            if self.context_tab(&c.b).is_none_or(|t| t.target() != target) {
                return Err("请先选中原页面，再核对授权".into());
            }
            return self.show(c, Sheet::Tool(Tool::Agent), anchor, bounds, 0, w, cx);
        }
        if layer.what != Sheet::Tool(Tool::Agent)
            || self
                .context_tab(&c.b)
                .is_none_or(|t| t.target() != layer.target)
        {
            return Err("授权页面已变化，请重新选择".into());
        }
        if a == Choice::Separate {
            self.show(c, Sheet::Create, anchor, bounds, 1, w, cx)?;
            self.set(crate::ui::Field::Name, "独立协作", w, cx);
            return Ok(());
        }
        match a {
            Choice::StopReading(lease) => {
                if c.control.current_lease(layer.target.tab) != Some(lease) {
                    return Err("授权已变化".into());
                }
                c.control.reading.remove(&layer.target.tab);
                c.repaint();
                return Ok(());
            }
            Choice::Reading(lease, hash) => {
                let from = layer.target;
                let (pages, digest) = Self::reading_order(c, from)?;
                let grant = c
                    .hub
                    .grants()
                    .into_iter()
                    .find(|g| g.target == from && g.lease == lease && !g.write)
                    .ok_or("当前页只读许可已失效")?;
                if digest != hash
                    || !c.agent_origin(from)
                    || c.hub.policy(grant).is_none_or(|p| p.custom())
                    || grant.ttl_ms < 2000
                {
                    return Err("请重新核对页面和授权".into());
                }
                c.control.reading.insert(
                    from.tab,
                    (
                        Instant::now() + Duration::from_millis(grant.ttl_ms as u64),
                        pages,
                    ),
                );
                c.repaint();
                return Ok(());
            }
            Choice::Transfer(client, lease, from) => {
                let to = layer.target;
                c.b.resolve(from)?;
                if !c.agent_origin(from)
                    || c.control.active(to.tab)
                    || c.control.current_lease(from.tab) != Some(lease)
                {
                    return Err("页面或授权已变化".into());
                }
                let offer = c.hub.transfer_offer(client, lease, from, to)?;
                c.drop_grant(from.tab, true);
                c.control.options.insert(
                    (offer, to),
                    Options {
                        seconds: 90,
                        ..Options::default()
                    },
                );
                if let Err(e) = c.authorize(offer, to, false) {
                    c.hub.reject(offer);
                    return Err(e);
                }
                cx.notify();
                return Ok(());
            }
            Choice::ShowInstance(show) => {
                let t = c.b.resolve(layer.target)?;
                if c.hub.instance().is_none()
                    || c.b.private(t.id)
                    || t.transient.is_some()
                    || t.act.restricted
                {
                    return Err("本机连接不可用".into());
                }
                c.control.reveal = show.then(|| (self.id, layer.target, Instant::now()));
                c.repaint();
                cx.notify();
                return Ok(());
            }
            Choice::Follow(id) | Choice::Discard(id) => {
                let p = c
                    .control
                    .links
                    .get(&id)
                    .filter(|p| p.target == layer.target)
                    .ok_or("原导航草稿已失效")?;
                if matches!(a, Choice::Follow(_)) {
                    let t = c.b.resolve(p.target)?;
                    if !c.agent_origin(p.target)
                        || p.created.elapsed() >= Duration::from_secs(60)
                        || !c
                            .hub
                            .grants()
                            .iter()
                            .any(|g| g.lease == p.lease && g.target == p.target)
                        || agent_link(&t.url, &p.url).is_none()
                        || t.act.dirty
                        || t.act.non_replayable
                    {
                        return Err("原网页、授权或草稿已变化，未导航".into());
                    }
                    let url = p.url.clone();
                    c.navigate(layer.target.tab, &url)?;
                    self.stack.clear();
                    self.for_shell(w, cx);
                }
                c.control.links.remove(&id);
                c.repaint();
                cx.notify();
                return Ok(());
            }
            Choice::Batch(id)
            | Choice::Destination(id)
            | Choice::Preview(id)
            | Choice::Records(id)
            | Choice::Pick(id, _, _)
            | Choice::Bookmark(id) => {
                let r = c.agent_pending(id, layer.target)?;
                match a {
                    Choice::Destination(_) if matches!(r.action, AgentAction::Download { .. }) => {
                        let url = c.agent_link_for(&r)?;
                        let (plan, rev, _) = c.agent_download_plan(r.target, id, &url)?;
                        c.control.reviews.insert(
                            id,
                            (
                                r.target,
                                Review::Destination(plan.directory, plan.name, url, rev),
                            ),
                        );
                    }
                    Choice::Batch(_) if matches!(&r.action,AgentAction::Organize{task} if matches!(task.as_str(),"selected_first"|"selected_last")) =>
                    {
                        let snapshot = Self::agent_batch(c, r.target)?;
                        c.control
                            .reviews
                            .insert(id, (r.target, Review::Batch(snapshot)));
                    }
                    Choice::Preview(_) => self.agent_preview_png(c, &r)?,
                    Choice::Bookmark(_) => {
                        c.control.reviews.remove(&id);
                        let bookmark = c.agent_bookmark(&r)?;
                        c.control
                            .reviews
                            .insert(id, (r.target, Review::Bookmark(bookmark)));
                    }
                    Choice::Records(_) if matches!(r.action, AgentAction::Material) => {
                        c.agent_review_material(&r, None, self.text(crate::ui::Field::Query, cx))?
                    }
                    Choice::Pick(_, record, version)
                        if matches!(r.action, AgentAction::Material) =>
                    {
                        c.agent_review_material(&r, Some((record, version)), String::new())?
                    }
                    _ => return Err("本次未获准读取该类内容".into()),
                }
                c.repaint();
                cx.notify();
                return Ok(());
            }
            _ => {}
        }
        let id = match a {
            Choice::Duration(v, _) | Choice::Scope(v, _) | Choice::Settings(v) => v,
            _ => return Err("授权设置已变化".into()),
        };
        if !c.hub.is_pending(id) {
            return Err("该申请已过期".into());
        }
        let options = c.control.options.entry((id, layer.target)).or_default();
        match a {
            Choice::Settings(_) => options.open ^= true,
            Choice::Duration(_, v) if matches!(v, 0 | 30 | 90 | 180 | 300) => options.seconds = v,
            Choice::Scope(_, 0) => options.policy.scroll ^= true,
            Choice::Scope(_, 1) => options.policy.fill ^= true,
            Choice::Scope(_, 2) => options.policy.click ^= true,
            Choice::Scope(_, 3) => options.policy.note ^= true,
            Choice::Scope(_, 4) => options.policy.screenshot ^= true,
            Choice::Scope(_, 5) => options.policy.material ^= true,
            Choice::Scope(_, 6) => options.policy.open ^= true,
            Choice::Scope(_, 7) => options.policy.pair ^= true,
            Choice::Scope(_, 8) => options.policy.navigate ^= true,
            Choice::Scope(_, 9) => options.policy.download ^= true,
            Choice::Scope(_, 10) => options.policy.classify ^= true,
            Choice::Scope(_, 11) => options.policy.organize ^= true,
            Choice::Scope(_, 12) => options.policy.markdown ^= true,
            _ => return Err("授权选项无效".into()),
        }
        self.ui_dirty = true;
        c.repaint();
        cx.notify();
        Ok(())
    }
    pub fn agent_panel(&self, c: &Core, l: &Layer, m: &mut Panel) {
        let state = &c.control;
        let Ok(t) = c.b.resolve(l.target) else {
            m.status("授权的原页面已变化，请重新选择", Tone::Warn);
            return;
        };
        if c.b.private(t.id) || t.transient.is_some() || t.act.restricted {
            m.status("受保护、无痕与临时页不接受客户端控制", Tone::Warn);
            if state.instance.is_some() {
                m.danger("停止本机连接并撤权", Intent::Bridge(false));
            }
            return;
        }
        let on = c.hub.instance().is_some();
        let elegant = c.b.look(t.workspace).style == crate::prefs::Style::Elegant;
        m.badge = if on {
            format!("{} 个授权", state.count())
        } else {
            "未开启".into()
        };
        if !on {
            if elegant {
                m.section("当前授权范围");
                m.label("尚未授权任何客户端");
                m.line();
                m.section("本机连接");
            } else {
                m.section("仅在本机连接");
            }
            m.explain("允许本机 MCP 或命令行客户端申请当前标签的临时权限。连接后仍需核对身份，默认没有网页访问权。",Tone::Subtle);
            m.action("开启本机连接", Intent::Bridge(true));
            if elegant {
                m.line();
            }
            m.button(
                "↗",
                "Meta Muse",
                "当前标签与操控权限",
                Intent::Tool(Tool::Extensions),
            );
            m.section("独立协作");
            m.explain("可新建独立身份和线路，自行打开待处理的站点。只有在新页面再次明确授权后，客户端才能读取该页。",Tone::Subtle);
            if elegant {
                m.button(
                    "",
                    "准备独立工作区",
                    "选择身份与线路",
                    option(Choice::Separate),
                );
            } else {
                m.key("准备独立工作区", option(Choice::Separate));
            }
        } else {
            let pending = c.hub.pending();
            if !pending.is_empty() {
                m.status(
                    format!("{} 个申请待核对，确认前请检查启动程序与任务", pending.len()),
                    Tone::Accent,
                );
            } else if state.status.is_empty() {
                m.status("正在等待客户端请求", Tone::Accent);
            }
            if !state.status.is_empty() {
                m.status(&state.status, Tone::Accent);
            }
            let instance = c.hub.instance().unwrap_or_default();
            let path = std::env::current_exe()
                .ok()
                .and_then(|f| f.parent().map(|d| d.join("zhi-bridge.exe")))
                .unwrap_or_default();
            let launch = format!("\"{}\" --instance {instance} mcp", path.display());
            let Some(env) = c.b.env(t.environment) else {
                return;
            };
            let identity =
                crate::lab::project_badge(&c.b.identity_label(t.environment), t.environment, 16);
            let workspace =
                crate::lab::project_badge(&c.b.project_label(t.workspace), t.workspace, 16);
            if elegant {
                m.line();
                m.section("授权对象");
                m.label(format!("身份   {identity}"));
                m.label(format!("页面   {}", t.display()));
            } else {
                m.section(format!("{identity} · {}", t.display()));
            }
            m.explain(
                format!(
                    "工作区 {workspace}  /  身份 {}  /  标签 {}  /  文档 {}",
                    t.environment, t.id, l.target.document
                ),
                Tone::Subtle,
            );
            m.explain(
                format!("{} · {}", crate::navigation::host(&t.url), env.label()),
                Tone::Subtle,
            );
            let eligible = c.life.interactive()
                && !t.internal()
                && t.act.life == Life::Live
                && !t.act.restricted
                && t.act.doc != 0
                && env.ready()
                && !t.act.loading
                && t.act.error.is_empty()
                && !t.act.non_replayable;
            if !eligible {
                m.status(
                    "仅可授权加载成功且线路就绪的普通网页，表单提交页除外",
                    Tone::Warn,
                )
            }
            if state.requested.contains_key(&t.id) {
                m.key("撤回正在核对的授权", Intent::Takeover(t.id));
            }
            for grant in c.hub.grants() {
                let Some(origin) = c.b.tab(grant.target.tab) else {
                    continue;
                };
                if origin.scope() != t.scope() {
                    m.button(
                        "■",
                        "取回其他环境的授权",
                        format!("标签 {}", origin.id),
                        Intent::Takeover(origin.id),
                    );
                    continue;
                }
                let name = c
                    .hub
                    .client(grant.client)
                    .map(|v| v.process)
                    .unwrap_or_default();
                m.status(
                    format!(
                        "{name}  ·  {} 秒  ·  {}",
                        grant.ttl_ms / 1000,
                        if grant.write {
                            "受限交互"
                        } else {
                            "只读"
                        }
                    ),
                    Tone::Warn,
                );
                let active = c.hub.in_progress(grant);
                if active > 0 {
                    m.label(format!("{active} 项操作正在处理或等待确认"));
                }
                if active == 0 && eligible && origin.id != t.id && !state.active(t.id) {
                    m.explain(
                        format!(
                            "取回标签 {}（{}）并让 {name} 只读当前页 90 秒。原写权限失效。",
                            origin.id,
                            crate::navigation::host(&origin.url)
                        ),
                        Tone::Warn,
                    );
                    m.key(
                        "取回原页并授权当前页",
                        option(Choice::Transfer(grant.client, grant.lease, grant.target)),
                    );
                }
                if grant.target == l.target
                    && !grant.write
                    && c.hub.policy(grant).is_some_and(|p| !p.custom())
                {
                    if let Some((_, pages)) = state.reading.get(&t.id) {
                        m.label(format!("只读队列还剩 {} 页", pages.len()));
                        m.key("停止后台阅读", option(Choice::StopReading(grant.lease)));
                    } else if let Ok((rows, hash)) = Self::reading_order(c, l.target) {
                        m.section("后台阅读顺序");
                        for (page, title, _) in rows {
                            if let Ok(tab) = c.b.resolve(page) {
                                m.label(format!(
                                    "{} · {} · {}",
                                    page.tab,
                                    crate::navigation::host(&tab.url),
                                    title
                                ))
                            }
                        }
                        m.explain("确认后，客户端可在剩余授权期内依次读取以上文档。每次前进收回上一页，立即取回可终止整个队列。",Tone::Warn);
                        m.key(
                            "授权清单中的文档依次只读",
                            option(Choice::Reading(grant.lease, hash)),
                        );
                    } else {
                        m.label("勾选本页和同组的其他普通标签，可核对后台阅读顺序。")
                    }
                }
                if let Some(p) = c.hub.policy(grant)
                    && p.custom()
                {
                    m.explain(summary(p), Tone::Subtle);
                }
                m.button(
                    "■",
                    format!("立即取回 · {}", origin.display()),
                    format!("标签 {}", origin.id),
                    Intent::Takeover(origin.id),
                );
            }
            for (&id, p) in state.links.iter().filter(|(_, v)| v.target == l.target) {
                m.section("待决定的导航");
                m.paragraph(&p.url);
                m.explain(
                    "尚未向站点请求。前往时会结束此页授权，已排队的操作也会失效。",
                    Tone::Warn,
                );
                m.keys([
                    ("丢弃", option(Choice::Discard(id)), true),
                    ("取回并前往", option(Choice::Follow(id)), false),
                ]);
            }
            for (req, started) in &state.approvals {
                if req.target != l.target {
                    if c.b
                        .resolve(req.target)
                        .is_ok_and(|v| v.scope() == t.scope())
                    {
                        m.button(
                            "›",
                            format!("标签 {} 等待确认", req.target.tab),
                            "回原页",
                            option(Choice::Here(req.target)),
                        );
                    }
                    continue;
                }
                m.section(format!("单次确认 · {}", req.action.label()));
                let client = c
                    .hub
                    .client(req.client)
                    .map(|v| v.process)
                    .unwrap_or_default();
                m.label(format!(
                    "{client} · 剩余 {} 秒",
                    60u64.saturating_sub(started.elapsed().as_secs())
                ));
                let mut enabled = true;
                let mut confirm = "确认一次";
                match &req.action {
                    AgentAction::Click { element } => {
                        let Some(label) = c.hub.button_label(req) else {
                            m.explain(
                                "该控件的页面名称已失效，请让客户端重新读取页面。",
                                Tone::Warn,
                            );
                            m.key("拒绝本次操作", Intent::Decide(req.id, false));
                            continue;
                        };
                        m.explain(format!("网页按钮「{label}」 · {element}。点击会触发站点操作，请核对名称、来源和后果。"),Tone::Warn)
                    }
                    AgentAction::Note { body } => {
                        m.label(format!("写入本机 · 全文 {} 字", body.chars().count()));
                        m.paragraph(body);
                        m.label("笔记正文结束");
                    }
                    AgentAction::Markdown { body } => {
                        confirm = "另存这段文字";
                        m.explain(
                            format!(
                                "新建 Exports/{} · {} 字。正文按原文缩进保存，不展开外链。",
                                export_name(req),
                                body.chars().count()
                            ),
                            Tone::Warn,
                        );
                        m.paragraph(body);
                        m.label("待保存正文结束");
                    }
                    AgentAction::DownloadStatus => {
                        confirm = "只分享本次下载进度";
                        enabled = state
                            .downloads
                            .get(&req.target.tab)
                            .is_some_and(|v| v.target == req.target && v.lease == req.lease);
                        m.explain(if enabled {"仅报告当前授权最近一项下载的阶段。未确认或没有回执时不能认定已完成。"}else{"当前授权没有下载草稿，无法提供回执。"},Tone::Warn);
                    }
                    AgentAction::Organize { task } => {
                        confirm = req.action.label();
                        m.status(confirm, Tone::Accent);
                        if matches!(task.as_str(), "selected_first" | "selected_last") {
                            enabled = false;
                            if let Some((t, Review::Batch(snapshot))) = state.reviews.get(&req.id)
                                && *t == req.target
                                && Self::agent_batch(c, *t).as_ref() == Ok(snapshot)
                            {
                                for (item, title, _) in snapshot {
                                    m.label(format!("{} · {}", item.tab, title))
                                }
                                enabled = true;
                            }
                            m.key("核对已勾选的标签", option(Choice::Batch(req.id)));
                        }
                        m.explain(
                            match task.as_str() {
                                "selected_first" | "selected_last" => {
                                    "只整理以下勾选项，保留相对顺序。客户端收不到标签清单。"
                                }
                                "bookmarked" => {
                                    "仅分享当前网址在本身份下是否已有书签，不提供标题、目录或清单。"
                                }
                                "workspace" => {
                                    "新建空白工作区与独立身份，不切换过去，不授权新页面。"
                                }
                                "close_review" => "只打开普通关闭确认框，再次确认才会关闭页面。",
                                _ => {
                                    "仅移动当前授权标签，不改变身份、固定等级或其他标签之间的顺序。"
                                }
                            },
                            Tone::Warn,
                        );
                    }
                    AgentAction::Classify { folder } => {
                        confirm = "移动这条书签";
                        enabled = false;
                        m.explain("只能更改当前页已保存书签的本地分类。客户端不会收到书签、目录或页面清单。",Tone::Warn);
                        m.paragraph(format!("建议分类  {folder}"));
                        if let Some((target, Review::Bookmark(b))) = state.reviews.get(&req.id)
                            && *target == req.target
                            && c.agent_bookmark(req).as_ref() == Ok(b)
                        {
                            let prior = if b.folder.is_empty() {
                                "未分类"
                            } else {
                                b.folder.as_str()
                            };
                            m.label(format!("版本 {} · 原分类  {prior}", b.version));
                            m.paragraph(&b.title);
                            m.paragraph(&b.url);
                            enabled = true;
                        } else {
                            m.key("核对此页书签", option(Choice::Bookmark(req.id)));
                        }
                    }
                    AgentAction::Open { .. }
                    | AgentAction::Pair { .. }
                    | AgentAction::Navigate { .. }
                    | AgentAction::Download { .. } => {
                        match c.agent_link_for(req) {
                            Ok(url) => m.paragraph(url),
                            Err(e) => {
                                m.explain(e, Tone::Warn);
                                enabled = false;
                            }
                        }
                        let detail = match &req.action {
                            AgentAction::Open { .. } => {
                                confirm = "新建后台标签";
                                "在原环境添加一个后台标签，切到前台才加载。客户端无权访问新标签。"
                            }
                            AgentAction::Pair { .. } => {
                                confirm = "并排打开";
                                "立刻用原身份和线路打开右页。站点可能重定向或发起下载。客户端仅能访问原页面。"
                            }
                            AgentAction::Download { .. } => {
                                if let Some((target, Review::Destination(dir, name, _, _))) =
                                    state.reviews.get(&req.id)
                                    && *target == req.target
                                {
                                    m.paragraph(format!("保存到 {}", dir.join(name).display()));
                                    confirm = "确认公开下载并入队";
                                    "将立即按原身份线路启动内置公开下载，不带登录凭据。客户端收不到路径或文件。"
                                } else {
                                    m.key(
                                        "核对已记住的下载目录",
                                        option(Choice::Destination(req.id)),
                                    );
                                    confirm = "查看下载草稿";
                                    "仅创建普通下载草稿。客户端不能指定文件位置、确认下载或读取文件。"
                                }
                            }
                            _ => {
                                confirm = "准备导航草稿";
                                "仅准备前往此链接的草稿。由你决定是否取回并导航，原授权不会转到下一页。"
                            }
                        };
                        m.explain(detail, Tone::Warn);
                    }
                    AgentAction::Screenshot => {
                        confirm = "交付此图";
                        enabled = false;
                        m.explain("只交付截图工具中你选中、裁剪或遮挡后的这张图。对方收到后可能另行保存或交给模型。",Tone::Warn);
                        if state.inspect.contains_key(&req.id) {
                            m.label("正在生成实际预览…");
                        } else if let Some((
                            _,
                            Review::Image {
                                source,
                                png,
                                width,
                                height,
                                picture,
                            },
                        )) = state.reviews.get(&req.id)
                        {
                            if source.upgrade().is_some_and(|img| {
                                self.agent_screen(l.target)
                                    .is_ok_and(|s| Arc::ptr_eq(&s, &img))
                            }) {
                                m.image(picture.clone(), *width as f32 / *height as f32, 345.);
                                m.label(format!("PNG · {width} × {height} · {} 字节", png.len()));
                                enabled = true;
                            } else {
                                m.explain("截图选择已变化，原预览失效", Tone::Warn);
                                m.key("重新核对截图", option(Choice::Preview(req.id)));
                            }
                        } else {
                            m.key("核对截图工具中已选的图", option(Choice::Preview(req.id)));
                            m.label(
                                "若尚未准备，可拒绝此次申请，先在截图工具中选好范围并遮挡隐私。",
                            );
                        }
                    }
                    AgentAction::Material => {
                        confirm = "交付此正文";
                        enabled = false;
                        m.explain("只交付你在本项目中另行挑选并核对的正文。列表、链接、文件路径和其他资料不会交给客户端。",Tone::Warn);
                        if state.inspect.contains_key(&req.id) {
                            m.label("正在核对本机资料…");
                        } else {
                            match state.reviews.get(&req.id) {
                                Some((_, Review::Records(rows))) => {
                                    m.label("本项目匹配结果 · 每类至多 16 条");
                                    if rows.is_empty() {
                                        m.label("没有可交付的短摘录。可先手动保存一份 4096 字以内的内容。");
                                    }
                                    for (id, version, title) in rows {
                                        m.button(
                                            "›",
                                            title,
                                            format!("版本 {version}"),
                                            option(Choice::Pick(req.id, *id, *version)),
                                        );
                                    }
                                }
                                Some((_, Review::Text(v))) => {
                                    m.label(format!(
                                        "已处理部分敏感字段 · 资料 {} · 版本 {}",
                                        v.record, v.version
                                    ));
                                    m.paragraph(&v.text);
                                    m.label("交付正文结束。请再检查隐私与来源。");
                                    enabled = true;
                                }
                                _ => {}
                            }
                            m.label("查找笔记、摘录、书签、历史和来源，后三项只交付标题");
                            m.input(crate::ui::Field::Query);
                            m.key("从本机选择一份资料", option(Choice::Records(req.id)));
                        }
                    }
                    _ => enabled = false,
                }
                if enabled {
                    m.keys([
                        ("拒绝", Intent::Decide(req.id, false), true),
                        (confirm, Intent::Decide(req.id, true), false),
                    ]);
                } else {
                    m.key("拒绝本次申请", Intent::Decide(req.id, false));
                }
            }
            for client in pending {
                let id = client.offer;
                let settings = state
                    .options
                    .get(&(id, l.target))
                    .copied()
                    .unwrap_or_default();
                let p = settings.policy;
                if elegant {
                    m.line();
                }
                m.section(format!("申请方 · 桥接进程 {}", client.pid));
                m.paragraph(format!("启动程序   {}", client.process));
                m.explain(
                    format!(
                        "客户端自述  {} · {}",
                        client.name,
                        client.goal.as_deref().unwrap_or("未提供任务说明")
                    ),
                    Tone::Subtle,
                );
                if !eligible || state.active(t.id) {
                    m.key("拒绝申请", Intent::Reject(id));
                    continue;
                }
                m.explain("只读限当前页的可见文字、选段、普通控件、同源公开链接与表格，可核对本页标识和本次操作。客户端可能将内容交给模型。",Tone::Subtle);
                if p.custom() {
                    m.explain(
                        format!("额外允许{}。站点可能响应输入和点击。", summary(p)),
                        Tone::Warn,
                    );
                }
                let mut keys = vec![
                    ("拒绝".into(), Intent::Reject(id), false),
                    (
                        format!("只读 {} 秒", settings.length(false)),
                        Intent::Grant(id, false),
                        true,
                    ),
                ];
                if p.custom() {
                    keys.push((
                        format!("自定 {} 秒", settings.length(true)),
                        Intent::Grant(id, true),
                        false,
                    ));
                }
                m.chips(keys, 3);
                m.key(
                    if settings.open {
                        "收起权限设置"
                    } else {
                        "调整时长与可执行动作"
                    },
                    option(Choice::Settings(id)),
                );
                if settings.open {
                    m.chips(
                        [
                            (0, "默认"),
                            (30, "30 秒"),
                            (90, "90 秒"),
                            (180, "3 分钟"),
                            (300, "5 分钟"),
                        ]
                        .into_iter()
                        .map(|(v, name)| {
                            (
                                name.into(),
                                option(Choice::Duration(id, v)),
                                settings.seconds == v,
                            )
                        })
                        .collect(),
                        3,
                    );
                    for (i, (name, on)) in [
                        ("滚动页面", p.scroll),
                        ("填写空白的普通文本框", p.fill),
                        ("允许提出点击，每次另行确认", p.click),
                        ("允许提出保存笔记，每次另行确认", p.note),
                        ("逐次核对我选定的截图", p.screenshot),
                        ("逐次核对我选择的短资料", p.material),
                        ("逐次确认同站链接新建后台标签", p.open),
                        ("逐次确认同站链接配对打开", p.pair),
                        ("逐次确认导航草稿", p.navigate),
                        ("逐次确认下载草稿及分享本次进度", p.download),
                        ("逐次确认当前页书签分类", p.classify),
                        ("逐次核对排序、新建工作区、收藏状态或申请关闭", p.organize),
                        ("逐次核对并另存 Markdown", p.markdown),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        m.toggle(name, on, option(Choice::Scope(id, i as u8)));
                    }
                }
            }
            m.line();
            m.danger("停止本机连接并撤权", Intent::Bridge(false));
            if state.reveal.is_some_and(|(host, target, at)| {
                host == self.id && target == l.target && at.elapsed() < Duration::from_secs(30)
            }) {
                m.explain(
                    "仅供本机核对。点击编号收起，30 秒后自动隐藏。启动参数不包含页面权限。",
                    Tone::Warn,
                );
                m.key(
                    &format!("--instance {instance}"),
                    option(Choice::ShowInstance(false)),
                );
            } else {
                m.key("查看本次连接编号", option(Choice::ShowInstance(true)));
            }
            m.button("⛓", "复制本机 MCP 启动信息", "本次", Intent::Copy(launch));
            m.button(
                "›",
                "复制本机 CLI 启动信息",
                "JSON",
                Intent::Copy(format!("\"{}\" --instance {instance} cli", path.display())),
            );
            m.explain("启动信息仅本次运行有效。CLI 逐行接收 JSON，关闭输入即撤销授权。截图、资料、链接和下载草稿默认关闭。每个新页面都需单独授权。",Tone::Subtle);
            m.key("准备独立工作区", option(Choice::Separate));
        }
        {
            let offset = time::UtcOffset::current_local_offset().unwrap_or(time::UtcOffset::UTC);
            let logs = c.hub.audit();
            let own = logs
                .iter()
                .rev()
                .filter(|v| {
                    v.target.workspace == t.workspace && v.target.environment == t.environment
                })
                .take(12)
                .collect::<Vec<_>>();
            if !own.is_empty() {
                m.section("本项目近期操作")
            }
            for log in own {
                let text = match log.effect {
                    zhi_intelligence::Effect::Blocked => "未执行",
                    zhi_intelligence::Effect::Uncertain => "需核对",
                    zhi_intelligence::Effect::Completed => "已完成",
                };
                let at = time::OffsetDateTime::from_unix_timestamp((log.time_ms / 1000) as i64)
                    .ok()
                    .map(|t| t.to_offset(offset))
                    .map_or_else(
                        || "时间未知".to_string(),
                        |t| format!("{:02}:{:02}:{:02}", t.hour(), t.minute(), t.second()),
                    );
                m.label(format!(
                    "{at} · {} · 标签 {} · {}",
                    log.label, log.target.tab, text
                ));
                if log.effect == zhi_intelligence::Effect::Uncertain {
                    m.explain(
                        format!("请先检查结果，不自动重发。编号 {}", log.request),
                        Tone::Warn,
                    );
                }
            }
        }
    }
    pub fn agent_command(
        &mut self,
        c: &mut Core,
        a: Intent,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        if !c.life.interactive() && !matches!(a, Intent::Bridge(false)) {
            return Err("交互已暂停，未接受新的客户端请求".into());
        }
        let target = self
            .pop()
            .filter(|l| l.what == Sheet::Tool(Tool::Agent))
            .ok_or("请从原授权面板确认")?
            .target;
        match a {
            Intent::Bridge(true) => {
                let id = c.hub.start()?;
                c.control.instance = Some(id);
                c.control.status.clear();
            }
            Intent::Bridge(false) => c.stop_control(),
            Intent::Grant(client, write) => {
                if self.context_tab(&c.b).map(Tab::target) != Some(target) {
                    return Err("授权对象已变化，请重新打开面板".into());
                }
                c.authorize(client, target, write)?;
                self.stack.clear();
                self.for_shell(w, cx);
            }
            Intent::Decide(id, allow) => {
                if allow && self.context_tab(&c.b).map(Tab::target) != Some(target) {
                    return Err("请先回到请求的原页面".into());
                }
                if allow {
                    let r = c.agent_pending(id, target)?;
                    if matches!(
                        r.action,
                        AgentAction::DownloadStatus | AgentAction::Markdown { .. }
                    ) {
                        return self.agent_local_file(c, r, cx);
                    }
                    if matches!(r.action, AgentAction::Organize { .. }) {
                        return self.agent_organize(c, r, w, cx);
                    }
                    if r.action.link().is_some()
                        || matches!(
                            r.action,
                            AgentAction::Screenshot
                                | AgentAction::Material
                                | AgentAction::Classify { .. }
                        )
                    {
                        return self.agent_confirm_extra(c, r, w, cx);
                    }
                }
                c.decide(id, allow, target)?;
                if allow {
                    self.stack.clear();
                    self.for_shell(w, cx)
                }
            }
            Intent::Reject(id) => c.hub.reject(id),
            _ => return Err("请求已失效".into()),
        }
        c.repaint();
        Ok(())
    }
}

#[cfg(test)]
mod local_request_tests {
    use super::*;
    #[test]
    fn download_receipt_cannot_cross_grants_or_documents() {
        let mut c = Control::default();
        let t = Target {
            tab: 81,
            environment: 2,
            workspace: 4,
            document: 5,
        };
        c.confirmed.insert(
            t.tab,
            Grant {
                client: 7,
                lease: 9,
                target: t,
                write: true,
                ttl_ms: 60000,
            },
        );
        c.downloads.insert(
            t.tab,
            DownloadReceipt {
                lease: 8,
                target: t,
                request: 101,
                job: None,
            },
        );
        c.agent_enqueued(t, 101, 8);
        assert!(c.downloads[&t.tab].job.is_none());
        c.downloads.get_mut(&t.tab).unwrap().lease = 9;
        c.agent_enqueued(Target { document: 6, ..t }, 101, 9);
        c.agent_enqueued(t, 100, 10);
        assert!(c.downloads[&t.tab].job.is_none());
        c.agent_enqueued(t, 101, 11);
        c.agent_enqueued(t, 101, 12);
        assert_eq!(c.downloads[&t.tab].job, Some(11));
    }
    #[test]
    fn local_markdown_is_literal_and_never_replaced() {
        use std::fs;
        let root =
            std::env::temp_dir().join(format!("zhi-markdown-{}-{}", std::process::id(), now()));
        fs::create_dir(&root).unwrap();
        let name = "fixture.md";
        let path = root.join("Exports").join(name);
        let body = "雪山\n\n![x](https://example.invalid/)\n<script>";
        save_text(&root, name, body).unwrap();
        assert!(save_text(&root, name, "changed").is_err());
        let data = fs::read_to_string(&path).unwrap();
        assert_eq!(
            &data,
            "# 智浏览器 · 协作记录\n\n    雪山\n    \n    ![x](https://example.invalid/)\n    <script>\n"
        );
        fs::remove_file(path).unwrap();
        fs::remove_dir(root.join("Exports")).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
