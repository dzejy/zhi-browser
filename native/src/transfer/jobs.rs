//! Live transfers belong to the originating identity, even if the UI moves.
use super::*;
mod drag;
mod options;
use DownloadAction as A;
use DownloadPage as P;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};
use zhi_data::downloads::{
    Category, Command, Downloader, ExternalPreview, Organize, Phase, Request, Rule,
};

const TOOL: Tool = Tool::Downloads;
const SIZE: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadPage {
    List,
    New,
    Settings,
    Defaults,
    Folders,
    RemoveMemory,
    Preview,
    External,
    ConfirmProgram,
    ConfirmReceipt(u64),
    Item(u64),
    Parts(u64),
    Native(u64),
    Relink(u64),
    Confirm,
    Recycle,
    CancelNative(u64),
    OpenFile(u64),
    DragFile(u64),
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KindFilter {
    #[default]
    All,
    Queued,
    Working,
    Stopped,
    Failed,
    Completed,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Memory {
    Site,
    Extension,
    Scope,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadAction {
    DiscardDraft,
    Search,
    Filter(KindFilter),
    Select(u64),
    SelectPage,
    ClearSelection,
    Offset(usize),
    Preview,
    Start,
    FillName,
    Threads(usize),
    Retries(usize),
    Concurrency(usize),
    ApplyLimits,
    Organize(Organize),
    LoadDefaults,
    ProposeDefaults,
    SaveDefaults,
    UndoDefaults,
    ResetDefaults,
    Folders,
    FolderPage(usize),
    RemoveFolder(Option<usize>),
    ConfirmFolders,
    ResolveFolder,
    Remember(Memory, bool),
    Program(Downloader),
    Detect,
    UseDetected,
    Prepare,
    Handoff,
    ReleaseHandoff(u64),
    Apply(u64, Command),
    Batch(Command),
    Confirm,
    Relink(u64),
    Move(u64),
    Recover,
    Verify(u64),
    Open(u64),
    PrepareDrag(u64),
    CancelDrag(u64),
    Drag(u64),
    Reveal(u64),
    Copy(u64, bool),
    Native(u64, Command),
    RevealNative(u64),
    ForgetNative(u64),
}

pub(super) struct Native {
    pub(super) scope: Scope,
    uid: u64,
    pub(super) tab: u64,
    doc: u64,
    pub(super) id: u32,
    fingerprint: [u8; 32],
    name: String,
    path: Option<PathBuf>,
    pub(super) phase: Phase,
    received: u64,
    total: Option<u64>,
    speed: u64,
    reason: i64,
}

impl Native {
    pub(super) fn has_target(&self) -> bool {
        self.path.is_some()
    }
}

fn native_fingerprint(v: &serde_json::Value) -> [u8; 32] {
    if let Some(hex) = v["sha256"].as_str().filter(|raw| {
        raw.len() == 64
            && raw
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    }) {
        let nibble = |b: u8| {
            if b.is_ascii_digit() {
                b - b'0'
            } else {
                b - b'a' + 10
            }
        };
        let mut out = [0u8; 32];
        for (place, &[high, low]) in out.iter_mut().zip(hex.as_bytes().as_chunks::<2>().0) {
            *place = (nibble(high) << 4) | nibble(low);
        }
        return out;
    }
    v["url"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 32768)
        .map(|url| Sha256::digest(url.as_bytes()).into())
        .unwrap_or([0; 32])
}

impl Core {
    pub fn transfer_revoke_workspace(&mut self, workspace: Id) {
        if let Some(q) = &self.transfers.queue {
            for scope in self
                .transfers
                .owners
                .iter()
                .copied()
                .filter(|s| s.workspace == workspace)
            {
                if let Err(e) = q.set_scope_accessible(scope, false) {
                    self.transfers.error = e.to_string();
                }
            }
        }
        for task in self.transfers.native.iter().filter(|v| {
            v.scope.workspace == workspace && matches!(v.phase, Phase::Running | Phase::Paused)
        }) {
            if let Err(e) = self.host.send(zhi_engine::Command::Download {
                tab: task.tab,
                id: task.id,
                action: zhi_engine::DownloadAction::Cancel,
            }) {
                self.transfers.error = e.to_string();
            }
        }
        self.transfers
            .resources
            .keep(|r| r.scope.workspace != workspace);
        self.transfers.jobs.retain(|s, _| s.workspace != workspace);
        self.transfers.seen.retain(|s, _| s.workspace != workspace);
        self.transfers.owners.retain(|s| s.workspace != workspace);
        self.transfers
            .native
            .retain(|r| r.scope.workspace != workspace);
        self.transfers.resource_dirty = true;
        self.update_download_blocks();
    }
    pub(super) fn native_event(&mut self, e: &zhi_engine::Event) {
        let v = &e.data;
        let Ok(id) = u32::try_from(number(&v["id"])) else {
            return;
        };
        if id == 0 {
            return;
        }
        let phase = match v["status"].as_str() {
            Some("running") => Phase::Running,
            Some("paused") => Phase::Paused,
            Some("complete") => Phase::Completed,
            Some("canceled") => Phase::Cancelled,
            Some("failed") => Phase::Failed,
            _ => return,
        };
        if self.transfers.locked && phase.active() {
            // A callback can overtake a lock event, even after its tab closed.
            let has_target = v["path"]
                .as_str()
                .is_some_and(|p| Path::new(p).is_absolute());
            let action = if has_target {
                zhi_engine::DownloadAction::Pause
            } else {
                zhi_engine::DownloadAction::Cancel
            };
            if self
                .host
                .send(zhi_engine::Command::Download {
                    tab: e.tab,
                    id,
                    action,
                })
                .is_err()
            {
                self.transfers.error = "会话暂停后网页下载未确认暂停，请核对任务".into();
            }
        }
        let tasks = &mut self.transfers.native;
        let i = tasks.iter().position(|r| {
            r.id == id && r.tab == e.tab && r.doc == e.doc && r.scope.environment == e.env
        });
        let active = |task: &Native| {
            matches!(task.phase, Phase::Running | Phase::Paused) && task.fingerprint != [0; 32]
        };
        let was_active = i.is_some_and(|i| active(&tasks[i]));
        let job =
            if let Some(i) = i {
                let item = &mut tasks[i];
                if self.b.scope_private(item.scope)
                    || matches!(
                        item.phase,
                        Phase::Completed | Phase::Cancelled | Phase::Failed
                    )
                {
                    return;
                }
                item
            } else {
                let Some(tab) = self.b.tab(e.tab).filter(|t| {
                    t.act.doc == e.doc && t.environment == e.env && !self.b.private(e.tab)
                }) else {
                    return;
                };
                if tasks.len() >= 128 {
                    if let Some(pos) = tasks
                        .iter()
                        .rposition(|r| r.phase.finished() || r.phase == Phase::Failed)
                    {
                        tasks.remove(pos);
                    } else if tasks.len() >= 256 {
                        return;
                    }
                }
                let uid = self.transfers.next_native;
                self.transfers.next_native += 1;
                let name = v["name"]
                    .as_str()
                    .filter(|n| {
                        !n.is_empty()
                            && !n.contains(['\\', '/', ':', '?', '#'])
                            && !n.chars().any(|c| {
                                c.is_control()
                                    || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                            })
                    })
                    .unwrap_or("网页下载");
                tasks.push_front(Native {
                    scope: tab.scope(),
                    uid,
                    tab: tab.id,
                    doc: e.doc,
                    id,
                    fingerprint: native_fingerprint(v),
                    name: short(name, 160),
                    path: None,
                    phase,
                    received: 0,
                    total: None,
                    speed: 0,
                    reason: 0,
                });
                &mut tasks[0]
            };
        if job.fingerprint == [0; 32] {
            job.fingerprint = native_fingerprint(v);
        }
        job.phase = phase;
        job.speed = if phase.active() {
            number(&v["speed"])
        } else {
            0
        };
        job.received = number(&v["received"]);
        job.total = Some(number(&v["total"])).filter(|v| *v > 0);
        job.reason = v["reason"].as_i64().unwrap_or_default();
        // CEF can report Running before the user has approved a destination.
        // A failed final move may leave the received data at a separate .tmp.
        job.path = v["path"]
            .as_str()
            .filter(|s| !s.chars().any(char::is_control))
            .map(PathBuf::from)
            .filter(|p| p.is_absolute() && phase != Phase::Cancelled)
            .filter(|p| {
                phase != Phase::Failed
                    || p.extension()
                        .and_then(|v| v.to_str())
                        .is_some_and(|v| v.eq_ignore_ascii_case("tmp"))
            });
        self.transfers.resource_dirty = true;
        if was_active != active(job) {
            let scope = job.scope;
            self.transfers.owners.insert(scope);
            let hashes = tasks
                .iter()
                .filter(|r| r.scope == scope && active(r))
                .map(|r| r.fingerprint)
                .collect::<Vec<_>>();
            if let Some(q) = &self.transfers.queue {
                match q.replace_native(scope, &hashes) {
                    Ok(0) => {}
                    Ok(_) => {
                        if !self.transfers.locked
                            && let Some(ws) = self.b.space(scope.workspace)
                        {
                            self.notify(
                                ws.window,
                                crate::runtime::Notice::Message(
                                    "网页下载已开始，内置队列中同一地址的任务已暂停".into(),
                                ),
                            );
                        }
                    }
                    Err(err) => self.transfers.error = err.to_string(),
                }
            }
        }
    }
}

impl Transfers {
    fn native_job(&self, s: Scope, uid: u64) -> Fallible<&Native> {
        self.native
            .iter()
            .find(|j| j.scope == s && j.uid == uid)
            .ok_or_else(|| "下载已结束或移除".into())
    }
    pub(super) fn check_duplicate(&self, s: Scope, url: &str) -> Fallible {
        let fingerprint: [u8; 32] = Sha256::digest(url.as_bytes()).into();
        if self.native.iter().any(|j| {
            j.scope == s
                && j.fingerprint == fingerprint
                && matches!(j.phase, Phase::Running | Phase::Paused)
        }) {
            return Err("同一个网页任务仍在下载，先在原任务中查看进度".into());
        }
        Ok(())
    }
}

struct Confirmation {
    ids: Vec<u64>,
    command: Command,
    revision: u64,
    names: Vec<String>,
}
struct Move {
    job: u64,
    path: PathBuf,
    restore: bool,
}
pub(super) struct Jobs {
    pub(super) source: Option<(Target, u64)>,
    pub(super) controlled_draft: Option<(Target, String, String, super::resources::DraftKind)>,
    drag: drag::State,
    opening: Option<u64>,
    presets: options::Presets,
    query: String,
    filter: KindFilter,
    offset: usize,
    selected: HashSet<u64>,
    threads: usize,
    retries: usize,
    concurrency: Option<usize>,
    preview: Option<(Request, u64)>,
    confirm: Option<Confirmation>,
    relocate: Option<Move>,
    kind: Downloader,
    proposal: Arc<Mutex<Option<ExternalPreview>>>,
    detected: Option<PathBuf>,
}
impl Default for Jobs {
    fn default() -> Self {
        Self {
            source: None,
            controlled_draft: None,
            drag: drag::State::default(),
            opening: None,
            presets: options::Presets::default(),
            query: String::new(),
            filter: KindFilter::All,
            offset: 0,
            selected: HashSet::new(),
            threads: 4,
            retries: 2,
            concurrency: None,
            preview: None,
            confirm: None,
            relocate: None,
            kind: Downloader::Idm,
            proposal: Arc::default(),
            detected: None,
        }
    }
}
impl Jobs {
    pub(super) fn pending_file(&self) -> bool {
        self.opening.is_some() || self.has_drag()
    }
    pub(super) fn clear_files(&mut self) {
        self.clear_drag();
        self.opening = None;
    }
    pub(super) fn reset_authority(&mut self) {
        self.clear_files();
        self.presets.reset();
        self.source = None;
        self.controlled_draft = None;
        self.preview = None;
        self.confirm = None;
        self.relocate = None;
        self.proposal = Arc::default();
        self.selected.clear();
    }
}
fn do_(a: A) -> Intent {
    action(TransferAction::Download(a))
}
fn go(p: P) -> Intent {
    page(Page::Downloads(p))
}
fn phase_label(p: Phase) -> &'static str {
    match p {
        Phase::Queued => "等待中",
        Phase::Running => "下载中",
        Phase::Paused => "已暂停",
        Phase::Completed => "已完成",
        Phase::Verifying => "校验中",
        Phase::Failed => "失败",
        Phase::Changed => "来源已变",
        Phase::Cancelled => "已取消",
    }
}
fn cmd_label(c: Command) -> &'static str {
    match c {
        Command::Pause => "暂停",
        Command::Resume => "继续",
        Command::Cancel => "取消下载",
        Command::Retry => "重试",
        Command::Restart => "重新开始",
        Command::Forget => "清除记录",
        Command::Priority(x) if x > 0 => "优先",
        Command::Priority(_) => "普通",
    }
}
pub(super) fn category(c: Category) -> &'static str {
    match c {
        Category::Video => "视频",
        Category::Audio => "音频",
        Category::Image => "图片",
        Category::Document => "文档",
        Category::Archive => "压缩包",
        Category::Other => "其他",
    }
}
fn rule_label(r: &Rule) -> String {
    match r {
        Rule::Extension(e) => format!("扩展名 .{e}"),
        Rule::Site(s) => format!("站点 {s}"),
        Rule::Environment => "当前工作区与环境".into(),
    }
}
fn rule(which: Memory, url: &str, name: &str) -> Fallible<Rule> {
    Ok(match which {
        Memory::Scope => Rule::Environment,
        Memory::Site => Rule::Site(
            url::Url::parse(url)
                .ok()
                .and_then(|u| u.host_str().map(str::to_owned))
                .ok_or("请先填写完整的下载链接")?,
        ),
        Memory::Extension => Rule::Extension(
            Path::new(name)
                .extension()
                .and_then(|v| v.to_str())
                .ok_or("请填写含扩展名的文件名")?
                .into(),
        ),
    })
}
fn permitted_open(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "txt"
            | "jpg"
            | "jpeg"
            | "png"
            | "gif"
            | "webp"
            | "pdf"
            | "mp4"
            | "mp3"
            | "wav"
            | "flac"
            | "webm"
    )
}
fn progress(m: &mut Panel, p: Phase, received: u64, total: Option<u64>, speed: u64) {
    let tone = match p {
        Phase::Completed => Tone::Good,
        Phase::Failed | Phase::Changed => Tone::Bad,
        Phase::Queued | Phase::Cancelled | Phase::Paused => Tone::Subtle,
        _ => Tone::Accent,
    };
    let mut note = bytes(received);
    if let Some(limit) = total.filter(|n| *n > 0) {
        let fraction = (received as f64 / limit as f64).clamp(0., 1.);
        if !p.finished() {
            Summary::meter(m, fraction as f32, tone)
        }
        let percent = (u128::from(received.min(limit)) * 100) / u128::from(limit);
        note = format!("{note} / {} · {percent}%", bytes(limit));
    }
    if speed > 0 {
        note.push_str(&format!(" · {}/s", bytes(speed)))
    }
    m.status(note, tone)
}
fn controls(m: &mut Panel, j: &Job) {
    if j.unconfirmed_file() {
        m.key("先核验本地提交结果", do_(A::Verify(j.id)))
    }
    let cmd = |what| do_(A::Apply(j.id, what));
    match j.phase {
        Phase::Queued | Phase::Running | Phase::Verifying => m.keys([
            ("暂停", cmd(Command::Pause), false),
            ("取消下载", cmd(Command::Cancel), false),
        ]),
        Phase::Paused | Phase::Failed => {
            let op = if j.phase == Phase::Paused {
                Command::Resume
            } else {
                Command::Retry
            };
            if j.received == 0 || j.resumable {
                m.key(cmd_label(op), cmd(op))
            }
            m.keys([
                ("重新开始", cmd(Command::Restart), false),
                ("取消下载", cmd(Command::Cancel), false),
            ])
        }
        Phase::Changed | Phase::Cancelled => m.key("重新开始", cmd(Command::Restart)),
        Phase::Completed => m.keys([
            ("在文件夹中显示", do_(A::Reveal(j.id)), false),
            ("复制路径", do_(A::Copy(j.id, true)), false),
        ]),
    }
}
fn day(created_ms: i64) -> String {
    let Ok(at) = time::OffsetDateTime::from_unix_timestamp(created_ms.div_euclid(1000)) else {
        return "日期无法识别".into();
    };
    match time::UtcOffset::local_offset_at(at)
        .ok()
        .and_then(|zone| at.checked_to_offset(zone))
    {
        Some(local) => local.date().to_string(),
        None => format!("{} UTC", at.date()),
    }
}
fn file_icon(category: Category) -> &'static str {
    match category {
        Category::Video => "▶",
        Category::Audio => "♪",
        Category::Image => "▧",
        Category::Document => "▤",
        Category::Archive => "▥",
        Category::Other => "↓",
    }
}
fn job_row(m: &mut Panel, j: &Job, selected: Option<bool>) {
    let icon = match selected {
        Some(true) => "✓",
        Some(false) => "○",
        None => match j.phase {
            Phase::Completed => "✓",
            Phase::Failed | Phase::Changed => "!",
            _ => file_icon(j.category),
        },
    };
    if let Some(yes) = selected {
        m.button(
            icon,
            &j.name,
            format!("{} · {}", category(j.category), phase_label(j.phase)),
            do_(A::Select(j.id)),
        );
        m.keys([
            (
                if yes { "取消选择" } else { "选择" },
                do_(A::Select(j.id)),
                yes,
            ),
            ("详情", go(P::Item(j.id)), false),
        ])
    } else {
        m.button(icon, &j.name, phase_label(j.phase), go(P::Item(j.id)))
    }
    progress(m, j.phase, j.received, j.total, j.speed);
    if selected.is_none()
        && matches!(
            j.phase,
            Phase::Running | Phase::Paused | Phase::Queued | Phase::Failed
        )
    {
        controls(m, j)
    }
}
fn native_row(m: &mut Panel, j: &Native) {
    m.button(
        "◈",
        &j.name,
        format!("网页 · {}", phase_label(j.phase)),
        go(P::Native(j.uid)),
    );
    progress(m, j.phase, j.received, j.total, j.speed)
}
impl Jobs {
    fn matches(&self, p: Phase) -> bool {
        match self.filter {
            KindFilter::All => true,
            KindFilter::Working => p.active(),
            KindFilter::Completed => p == Phase::Completed,
            KindFilter::Failed => matches!(p, Phase::Changed | Phase::Failed),
            KindFilter::Stopped => matches!(p, Phase::Paused | Phase::Cancelled),
            KindFilter::Queued => p == Phase::Queued,
        }
    }
    fn filtered<'a>(&self, rows: &'a [Job]) -> Vec<&'a Job> {
        rows.iter()
            .filter(|j| {
                self.matches(j.phase)
                    && (self.query.is_empty()
                        || j.name.to_lowercase().contains(&self.query)
                        || j.url.to_lowercase().contains(&self.query)
                        || category(j.category).contains(&self.query))
            })
            .collect()
    }
}
fn native_panel(m: &mut Panel, j: &Native) {
    m.title = "网页下载".into();
    native_row(m, j);
    m.explain(
        format!(
            "原页面 #{} · 文档 #{}\n由原浏览环境接收。登录信息与来源网址不会交给外部程序。",
            j.tab, j.doc
        ),
        Tone::Subtle,
    );
    if j.phase == Phase::Failed && j.has_target() {
        m.explain(
            "未能保存到所选位置。请核对同目录下保留的临时文件。原目标没有被覆盖，临时文件尚未经过内容校验。",
            Tone::Warn,
        )
    } else if j.phase == Phase::Failed {
        m.explain(
            format!(
                "引擎中断，原因码 {}。请回到来源页核对登录和保存权限，再发起下载。",
                j.reason
            ),
            Tone::Warn,
        )
    }
    if let Some(path) = &j.path {
        m.paragraph(path.display().to_string());
        if matches!(j.phase, Phase::Completed | Phase::Failed) {
            m.key("在文件夹中显示", do_(A::RevealNative(j.uid)))
        }
    }
    if matches!(j.phase, Phase::Running | Phase::Paused) {
        if !j.has_target() {
            m.explain(
                "请在系统保存对话框选择位置。确认前可以取消本次下载。",
                Tone::Subtle,
            );
            m.key("取消下载", go(P::CancelNative(j.uid)));
            return;
        }
        let cmd = if j.phase == Phase::Running {
            Command::Pause
        } else {
            Command::Resume
        };
        m.keys([
            (cmd_label(cmd), do_(A::Native(j.uid, cmd)), true),
            ("取消下载", go(P::CancelNative(j.uid)), false),
        ])
    } else {
        m.key("移除本次显示，保留文件", do_(A::ForgetNative(j.uid)))
    }
}
fn details(m: &mut Panel, j: &Job) {
    m.title = "下载详情".into();
    m.badge = phase_label(j.phase).into();
    m.paragraph(&j.name);
    progress(m, j.phase, j.received, j.total, j.speed);
    if !j.error.is_empty() {
        m.explain(&j.error, Tone::Warn)
    }
    if j.phase == Phase::Changed {
        m.explain(
            "远端内容或长度已变化。现有片段保留，重新开始会先放弃这些片段。",
            Tone::Warn,
        )
    }
    controls(m, j);
    if !j.phase.finished() {
        m.keys([
            (
                "普通顺序",
                do_(A::Apply(j.id, Command::Priority(0))),
                j.priority == 0,
            ),
            (
                "排到前面",
                do_(A::Apply(j.id, Command::Priority(10))),
                j.priority > 0,
            ),
        ])
    }
    m.section(format!("来源和保存位置 · {}", day(j.created_ms)));
    m.label(format!(
        "{} · 页面 #{} · 文档 #{} · 线路版本 {}",
        category(j.category),
        j.tab,
        j.document,
        j.revision
    ));
    m.paragraph(&j.url);
    m.key("复制公开链接", do_(A::Copy(j.id, false)));
    m.paragraph(j.path.display().to_string());
    m.button(
        "∷",
        "查看分片与校验",
        format!("{} 片", j.parts.len()),
        go(P::Parts(j.id)),
    );
    if j.phase == Phase::Completed {
        if let Some(old) = &j.recovery_from {
            m.explain(format!("原位置为 {}", old.display()), Tone::Subtle);
            m.key("还原到原位置", do_(A::Move(j.id)));
        } else {
            if permitted_open(&j.path) {
                m.key("校验并打开文件…", go(P::OpenFile(j.id)))
            }
            if drag::permitted(&j.path) {
                m.key("拖到其他应用…", go(P::DragFile(j.id)))
            }
            m.key("文件已挪动，重新定位", go(P::Relink(j.id)));
            m.danger("移到可恢复目录…", do_(A::Move(j.id)));
        }
    }
    if !j.phase.active() && j.phase != Phase::Queued {
        m.key("只清除记录…", do_(A::Apply(j.id, Command::Forget)))
    }
}
fn parts(m: &mut Panel, j: &Job) {
    m.title = "分片与校验".into();
    m.paragraph(&j.name);
    m.label(format!(
        "已尝试 {} 次 · {}",
        j.attempts,
        if j.resumable {
            "支持核对版本后续传"
        } else {
            "无稳定续传条件"
        }
    ));
    for p in &j.parts {
        let end = p
            .end
            .and_then(|n| n.checked_sub(1))
            .map(|n| n.to_string())
            .unwrap_or_else(|| "末尾".into());
        m.section(format!("第 {} 片 · {} – {}", p.index + 1, p.start, end));
        progress(
            m,
            j.phase,
            p.written,
            p.end.and_then(|n| n.checked_sub(p.start)),
            0,
        );
        if !p.sha256.is_empty() {
            m.explain(&p.sha256, Tone::Subtle)
        }
    }
    if !j.sha256.is_empty() {
        m.section("SHA-256");
        m.paragraph(&j.sha256);
        m.key("重新校验文件", do_(A::Verify(j.id)))
    } else {
        m.label("完成后会显示整份文件摘要")
    }
}

impl Shell {
    pub(super) fn download_panel(&self, c: &Core, l: &Layer, m: &mut Panel, _cx: &Cx, page: Page) {
        let scope = owner(l.target);
        let state = &self.transfer_ui.jobs;
        let rows = c.transfers.jobs(scope);
        let native: Vec<_> = c
            .transfers
            .native
            .iter()
            .filter(|j| j.scope == scope)
            .collect();
        let Some(env) = c.b.env(scope.environment) else {
            return;
        };
        let route = if env.ready() {
            env.label()
        } else {
            "线路未就绪"
        };
        m.label(format!("{} · {route}", label_scope(c, scope)));
        let Page::Downloads(p) = page else {
            let active = rows.iter().filter(|j| j.phase.active()).count()
                + native.iter().filter(|j| j.phase.active()).count();
            let pending = rows.iter().filter(|j| j.phase == Phase::Queued).count();
            m.badge = if active > 0 {
                format!("{active} 项进行中")
            } else {
                format!("{} 项", rows.len() + native.len())
            };
            let (queued, attention, complete) = c.transfers.summary(scope);
            if queued + attention + complete > 0 {
                Summary::push(
                    m,
                    [
                        ("队列中", queued, Tone::Accent),
                        ("待处理", attention, Tone::Warn),
                        ("已完成", complete, Tone::Good),
                    ],
                );
            }
            m.keys([
                ("新建下载", go(P::New), true),
                ("全部任务", go(P::List), false),
                ("限速与并发", go(P::Settings), false),
            ]);
            if pending > 0 {
                m.label(format!("另有 {pending} 个任务等待空位"))
            }
            if rows.is_empty() && native.is_empty() {
                m.section("还没有下载");
                m.explain(
                    "网页下载沿用当前身份。公开链接可在这里分片保存，断网后核对版本再继续。",
                    Tone::Subtle,
                );
                m.tool(Tool::Sniff);
            } else {
                let mut count = 0;
                for working in [true, false] {
                    for j in native
                        .iter()
                        .filter(|j| j.phase.active() == working)
                        .take(4 - count)
                    {
                        native_row(m, j);
                        count += 1
                    }
                    for j in rows
                        .iter()
                        .filter(|j| j.phase.active() == working)
                        .take(4 - count)
                    {
                        job_row(m, j, None);
                        count += 1
                    }
                }
                if rows.len() + native.len() > 4 {
                    m.key("查看全部下载", go(P::List))
                }
            }
            return;
        };
        match p {
            P::List => {
                m.title = "全部下载".into();
                m.input(field(4));
                m.action("筛选", do_(A::Search));
                m.chips(
                    [
                        (KindFilter::All, "全部"),
                        (KindFilter::Working, "进行中"),
                        (KindFilter::Queued, "等待"),
                        (KindFilter::Stopped, "暂停或取消"),
                        (KindFilter::Failed, "异常"),
                        (KindFilter::Completed, "完成"),
                    ]
                    .into_iter()
                    .map(|(id, name)| (name.into(), do_(A::Filter(id)), state.filter == id))
                    .collect(),
                    3,
                );
                let jobs = state.filtered(rows);
                let pages = jobs.len().div_ceil(SIZE).max(1);
                let current = state.offset.min(pages - 1);
                let count = state.selected.len();
                m.section(format!("内置队列 · {} 项 · 已选 {count}", jobs.len()));
                if count > 0 || !jobs.is_empty() {
                    m.keys([
                        ("选中本页", do_(A::SelectPage), false),
                        ("取消选择", do_(A::ClearSelection), false),
                    ]);
                    if count > 0 {
                        m.chips(
                            [
                                Command::Pause,
                                Command::Resume,
                                Command::Retry,
                                Command::Priority(10),
                                Command::Cancel,
                                Command::Forget,
                            ]
                            .into_iter()
                            .map(|cmd| (cmd_label(cmd).into(), do_(A::Batch(cmd)), false))
                            .collect(),
                            3,
                        );
                    }
                    if pages > 1 {
                        m.keys([
                            ("上一页", do_(A::Offset(current.saturating_sub(1))), false),
                            (
                                &format!("{} / {pages}", current + 1),
                                action(TransferAction::Refresh),
                                false,
                            ),
                            (
                                "下一页",
                                do_(A::Offset((current + 1).min(pages - 1))),
                                false,
                            ),
                        ])
                    }
                    let mut date = String::new();
                    for j in jobs.into_iter().skip(current * SIZE).take(SIZE) {
                        let created = day(j.created_ms);
                        if date != created {
                            date = created;
                            m.status(&date, Tone::Accent);
                        }
                        job_row(m, j, Some(state.selected.contains(&j.id)))
                    }
                }
                let captured: Vec<_> = native
                    .iter()
                    .filter(|j| {
                        state.matches(j.phase) && j.name.to_lowercase().contains(&state.query)
                    })
                    .collect();
                m.section(format!("网页下载 · 本次运行 {} 项", captured.len()));
                for j in captured {
                    native_row(m, j)
                }
            }
            P::New => {
                m.title = "新建下载".into();
                if let Some((_, url, name, kind)) = &state.controlled_draft {
                    m.title = kind.title().into();
                    m.paragraph(url);
                    m.paragraph(name);
                    m.explain(
                        "仅限内置队列。请逐项核对链接、文件名和目录，操作由你确认。",
                        Tone::Warn,
                    );
                    m.key("丢弃草稿，改为手动填写", do_(A::DiscardDraft));
                    if !self.permits_target(c, l.target) {
                        m.status("原页面已关闭或导航。请丢弃这份草稿后重新核对。", Tone::Warn);
                        return;
                    }
                } else {
                    m.input(field(1));
                    m.key("从链接取文件名", do_(A::FillName));
                    m.input(field(2));
                }
                m.input(field(3));
                m.keys([
                    ("选择文件夹", pick(3, Choose::Directory), false),
                    ("查找已记目录", do_(A::ResolveFolder), false),
                ]);
                m.action("核对下载", do_(A::Preview));
                if state.controlled_draft.is_none() {
                    m.key("交给外部下载器…", go(P::External));
                }
                m.section("内置队列选项");
                m.label("最大并行分片 · 服务器不支持时自动单路");
                m.chips(
                    [1, 2, 4, 8]
                        .into_iter()
                        .map(|n| (format!("{n} 片"), do_(A::Threads(n)), state.threads == n))
                        .collect(),
                    4,
                );
                m.label("临时故障自动重试上限");
                m.chips(
                    [0, 1, 2, 5]
                        .into_iter()
                        .map(|n| (format!("{n} 次"), do_(A::Retries(n)), state.retries == n))
                        .collect(),
                    4,
                );
                m.input(field(17));
                m.input(field(10));
                state.option_fields(m);
                m.section("目录记忆");
                m.explain("只用于此工作区和环境。先查找站点，再按扩展名匹配，最后使用环境目录。手填目录优先。",Tone::Subtle);
                for on in [true, false] {
                    m.chips(
                        [
                            (Memory::Site, "站点"),
                            (Memory::Extension, "格式"),
                            (Memory::Scope, "环境"),
                        ]
                        .into_iter()
                        .map(|(r, name)| {
                            (
                                format!("{}{name}", if on { "记住" } else { "移除" }),
                                do_(A::Remember(r, on)),
                                false,
                            )
                        })
                        .collect(),
                        3,
                    );
                }
            }
            P::Preview => {
                let Some((r, rev)) = &state.preview else {
                    m.status("请重新核对下载", Tone::Warn);
                    return;
                };
                m.title = "确认下载".into();
                m.paragraph(&r.url);
                let Ok(folder) = r.organized_directory() else {
                    m.status("目录需要重新核对", Tone::Warn);
                    return;
                };
                m.paragraph(folder.join(&r.name).display().to_string());
                m.explain(
                    format!(
                        "同名时自动另取名称。最多 {} 片，最多重试 {} 次，单任务{}。",
                        r.threads,
                        r.retries,
                        if r.limit_bps == 0 {
                            "不限速".to_string()
                        } else {
                            format!("限速 {}/s", bytes(r.limit_bps))
                        }
                    ),
                    Tone::Subtle,
                );
                if !r.expected_sha256.is_empty() {
                    m.section("预期 SHA-256");
                    m.paragraph(&r.expected_sha256)
                }
                if *rev != env.revision || !env.ready() {
                    m.explain("线路已变化，请返回重新核对。", Tone::Warn);
                    return;
                }
                if !self.permits_target(c, l.target) {
                    m.explain("原页面已关闭或导航，请在新页面重新核对来源。", Tone::Warn);
                    return;
                }
                m.explain("地址将保存在本地任务记录中。只下载获准使用的公开内容，不随请求携带登录信息，不跟随重定向。",Tone::Warn);
                m.action("确认公开且有权下载", do_(A::Start))
            }
            P::Defaults | P::Folders | P::RemoveMemory => state.option_panel(m, p),
            P::Settings => {
                m.title = "限速与并发".into();
                let limit = c.transfers.rate;
                m.label(format!(
                    "内置队列 · 本次运行 · 同时 {} 项 · {}",
                    c.transfers.concurrency,
                    if limit == 0 {
                        "不限速".to_owned()
                    } else {
                        format!("{}/s", bytes(limit))
                    }
                ));
                m.section("最大并发任务数");
                m.chips(
                    [1, 2, 3, 4, 6, 8, 10, 12]
                        .into_iter()
                        .map(|n| {
                            (
                                format!("{n}"),
                                do_(A::Concurrency(n)),
                                state.concurrency.unwrap_or(c.transfers.concurrency) == n,
                            )
                        })
                        .collect(),
                    4,
                );
                m.input(field(9));
                m.explain("单位为 KiB/s，输入 0 取消总上限，留空保留现有限速。总上限同时约束所有工作区内的公开分片下载。",Tone::Subtle);
                m.action("应用", do_(A::ApplyLimits));
                state.options_line(m)
            }
            P::External => {
                m.title = "外部下载器".into();
                if !env.ready() || !env.proxy.is_empty() {
                    m.explain("只允许在已就绪的直连环境中明确交接公开链接。", Tone::Warn);
                    return;
                }
                m.input(field(1));
                m.input(field(2));
                m.chips(
                    [
                        (Downloader::Idm, "IDM"),
                        (Downloader::Fdm, "FDM"),
                        (Downloader::Ndm, "NDM"),
                        (Downloader::Custom, "自选"),
                    ]
                    .into_iter()
                    .map(|(k, v)| (v.into(), do_(A::Program(k)), k == state.kind))
                    .collect(),
                    4,
                );
                m.input(field(8));
                m.keys([
                    ("选择程序", pick(8, Choose::File), false),
                    ("检查安装位置", do_(A::Detect), false),
                ]);
                if let Some(path) = &state.detected {
                    m.explain(path.display().to_string(), Tone::Subtle);
                    m.key("填入此路径", do_(A::UseDetected))
                }
                m.explain(
                    "仅检查程序文件并显示参数。确认交接后，程序按自己的设置联网、保存和记录网址。",
                    Tone::Warn,
                );
                m.action("检查并预览", do_(A::Prepare));
                if let Ok(queue) = c.transfers.queue() {
                    if let Some(rows) = queue.dispatches(scope) {
                        if !rows.is_empty() {
                            m.section(format!("本次会话的外部交接 · {} 项", rows.len()));
                            m.explain("仅记录启动回执。链接在本次会话暂时防重，若外部程序未收到，请先核查它的下载列表。",Tone::Subtle);
                        }
                        for receipt in rows {
                            m.button(
                                "›",
                                receipt.name,
                                format!("{} · 进程 {}", receipt.host, receipt.pid),
                                go(P::ConfirmReceipt(receipt.ticket)),
                            );
                        }
                    } else {
                        m.key("刷新交接记录", action(TransferAction::Refresh))
                    }
                }
            }
            P::ConfirmReceipt(ticket) => {
                m.title = "核对外部交接".into();
                let Some(receipt) = c
                    .transfers
                    .queue()
                    .ok()
                    .and_then(|q| q.dispatches(scope))
                    .and_then(|rows| rows.into_iter().find(|r| r.ticket == ticket))
                else {
                    m.status("记录已释放或正在写入，请返回刷新", Tone::Warn);
                    return;
                };
                m.section(&receipt.name);
                m.label(format!(
                    "{} · {}",
                    receipt.host,
                    super::migration::stamp(receipt.created_ms)
                ));
                m.label(format!("{:?} · 进程 {}", receipt.downloader, receipt.pid));
                m.explain(
                    match receipt.exit_code {
                        Some(code) => format!("启动程序退出码 {code}，请在外部程序中核对文件。"),
                        None => "已启动，未收到退出回执。请在外部程序中核对文件。".into(),
                    },
                    Tone::Subtle,
                );
                m.explain(
                    "清除此项仅解除浏览器的防重记录，不会停止外部进程或删除已下载文件。",
                    Tone::Warn,
                );
                m.key("已核对，允许再次提交", do_(A::ReleaseHandoff(ticket)))
            }
            P::ConfirmProgram => {
                m.title = "确认外部交接".into();
                let Ok(lock) = state.proposal.try_lock() else {
                    return;
                };
                let Some(proposal) = lock.as_ref() else {
                    m.status("请返回重新检查", Tone::Warn);
                    return;
                };
                m.paragraph(proposal.file().display().to_string());
                m.section("程序 SHA-256");
                m.paragraph(proposal.sha256());
                m.section("按顺序传入程序");
                for (i, arg) in proposal.arguments().iter().enumerate() {
                    m.paragraph(format!("{}  {arg}", i + 1))
                }
                m.explain("只可运行信任的程序。外部程序可能保留网址，不继承本浏览器的身份、限速、代理和校验设置。",Tone::Warn);
                m.key("确认有权下载并启动此程序", do_(A::Handoff))
            }
            P::Item(id) | P::Parts(id) | P::Relink(id) | P::OpenFile(id) | P::DragFile(id) => {
                let Some(j) = rows.iter().find(|j| j.id == id) else {
                    m.status("任务已移除", Tone::Warn);
                    return;
                };
                match p {
                    P::Item(_) => details(m, j),
                    P::Parts(_) => parts(m, j),
                    P::DragFile(_) => drag::panel(m, j, &state.drag),
                    P::OpenFile(_) => {
                        m.title = "检查本地文件".into();
                        m.paragraph(j.path.display().to_string());
                        m.explain(
                            "将使用系统关联程序打开。摘要只能比对下载时的内容，请确认信任来源。",
                            Tone::Warn,
                        );
                        m.key("校验一致后打开", do_(A::Open(id)))
                    }
                    _ => {
                        m.title = "重新定位".into();
                        m.paragraph(j.path.display().to_string());
                        m.input(field(16));
                        m.key("选择现有文件", pick(16, Choose::File));
                        m.explain(
                            "核对长度和 SHA-256 后更新任务位置，不移动磁盘文件。",
                            Tone::Subtle,
                        );
                        m.action("校验并重新关联", do_(A::Relink(id)))
                    }
                }
            }
            P::Native(uid) | P::CancelNative(uid) => {
                let Ok(j) = c.transfers.native_job(scope, uid) else {
                    m.status("任务已移除", Tone::Warn);
                    return;
                };
                if matches!(p, P::Native(_)) {
                    native_panel(m, j)
                } else {
                    m.paragraph(&j.name);
                    m.explain("取消后网页分片可能无法恢复。", Tone::Warn);
                    m.danger("确认取消网页下载", do_(A::Native(uid, Command::Cancel)))
                }
            }
            P::Confirm => {
                let Some(plan) = &state.confirm else {
                    m.status("请重新选择任务", Tone::Warn);
                    return;
                };
                m.title = cmd_label(plan.command).into();
                m.label(format!("{} 个内置任务", plan.ids.len()));
                for name in plan.names.iter().take(20) {
                    m.paragraph(name)
                }
                if plan.names.len() > 20 {
                    m.label(format!("另有 {} 项", plan.names.len() - 20))
                }
                m.explain(match plan.command{
                    Command::Forget=>"保留已保存文件，移除任务记录和未完成的临时分片。移除后无法通过此任务还原文件。",
                    Command::Restart=>"现存临时分片将被放弃，核对当前线路后从头下载。",
                    Command::Cancel=>"取消任务后仍可查看记录或重新开始。",
                    _=>"请核对当前环境和任务。状态不匹配时整批保留原状。"
                },Tone::Warn);
                m.key("确认", do_(A::Confirm))
            }
            P::Recycle => {
                let Some(plan) = &state.relocate else { return };
                m.title = if plan.restore {
                    "还原文件"
                } else {
                    "移除文件"
                }
                .into();
                m.paragraph(plan.path.display().to_string());
                if plan.restore {
                    if let Some(old) = rows
                        .iter()
                        .find(|j| j.id == plan.job)
                        .and_then(|j| j.recovery_from.as_ref())
                    {
                        m.paragraph(format!("还原至 {}", old.display()))
                    }
                    m.key("核对后还原，拒绝覆盖", do_(A::Recover))
                } else {
                    m.explain("将该文件移至同一磁盘下的“智浏览器已移除”目录，任务保留还原入口。摘要不符或磁盘不支持时保留原文件。",Tone::Warn);
                    m.danger("确认移入可恢复目录", do_(A::Recover))
                }
            }
        }
    }

    fn draft_fields(&self, t: Target, cx: &Cx) -> Fallible<(String, String)> {
        if let Some((target, url, name, _)) = &self.transfer_ui.jobs.controlled_draft {
            if *target != t {
                return Err("原页面或身份已变化，请丢弃过期草稿".into());
            }
            return Ok((url.clone(), name.clone()));
        }
        Ok((
            self.text(field(1), cx).trim().to_owned(),
            self.text(field(2), cx).trim().to_owned(),
        ))
    }
    fn public_request(&self, c: &Core, t: Target, cx: &Cx, external: bool) -> Fallible<Request> {
        let scope = owner(t);
        let env =
            c.b.env(scope.environment)
                .filter(|e| e.ready() && !e.private)
                .ok_or("需要就绪的普通环境")?;
        let draft = &self.transfer_ui.jobs;
        let (url, mut name) = self.draft_fields(t, cx)?;
        if name.is_empty() {
            name = Request::suggested_name(&url).map_err(detail)?
        }
        if let Some((target, saved_url, saved_name, _)) = &draft.controlled_draft
            && (external || *target != t || *saved_url != url || *saved_name != name)
        {
            return Err("此草稿仅允许在原页面核对后提交内置队列，其他下载请先丢弃草稿".into());
        }
        c.transfers.check_duplicate(scope, &url)?;
        let mut req = Request {
            scope,
            tab: t.tab,
            document: t.document,
            url,
            name,
            public: true,
            strict: !env.proxy.is_empty(),
            ..Default::default()
        };
        if !external {
            req.directory = PathBuf::from(self.text(field(3), cx).trim());
            req.limit_bps = draft.presets.limit(&self.text(field(17), cx))?;
            req.organize = draft.presets.organize;
            req.threads = draft.threads;
            req.retries = draft.retries;
            req.expected_sha256 = self.text(field(10), cx).trim().to_ascii_lowercase();
        }
        req.validate_public().map_err(detail)?;
        Ok(req)
    }
    fn submit_jobs(&mut self, c: &mut Core, target: Target, plan: Confirmation) -> Fallible {
        let q = c.transfers.queue()?.clone();
        let scope = owner(target);
        let count = plan.ids.len();
        let cmd = plan.command;
        if matches!(cmd, Command::Resume | Command::Retry | Command::Restart) {
            let env = c.b.env(scope.environment).ok_or("找不到原环境")?;
            if !env.ready() || env.revision != plan.revision {
                return Err("请重新核对任务和当前线路".into());
            }
            for id in &plan.ids {
                let row = c
                    .transfers
                    .jobs(scope)
                    .iter()
                    .find(|j| j.id == *id)
                    .ok_or("任务已移除")?;
                c.transfers.check_duplicate(scope, &row.url)?
            }
        }
        self.transfer_work(c, TOOL, target, move |_| {
            q.batch_approved(scope, &plan.ids, cmd, Some(plan.revision))
                .map_err(detail)?;
            Ok(Update::Transfer(
                json!({"did":"jobs","message":format!("已处理 {count} 项 · {}",cmd_label(cmd)),
                "forgot":cmd==Command::Forget}),
            ))
        })
    }

    pub(super) fn download_action(
        &mut self,
        c: &mut Core,
        l: &Layer,
        a: A,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let t = l.target;
        let scope = owner(t);
        let here = self.transfer_ui.page(TOOL);
        let expected = match a {
            A::Start => Some(P::Preview),
            A::Handoff => Some(P::ConfirmProgram),
            A::ReleaseHandoff(id) => Some(P::ConfirmReceipt(id)),
            A::Confirm => Some(P::Confirm),
            A::Recover => Some(P::Recycle),
            A::Relink(id) => Some(P::Relink(id)),
            A::Open(id) => Some(P::OpenFile(id)),
            A::PrepareDrag(id) | A::CancelDrag(id) | A::Drag(id) => Some(P::DragFile(id)),
            A::Native(uid, Command::Cancel) => Some(P::CancelNative(uid)),
            _ => None,
        };
        if expected.is_some_and(|p| here != Page::Downloads(p)) {
            return Err("下载确认已失效，请重新核对".into());
        }
        if self.transfer_ui.jobs.controlled_draft.is_some() && matches!(a, A::Prepare | A::Handoff)
        {
            return Err("受控草稿不转交外部程序".into());
        }
        if matches!(a, A::Preview | A::Prepare | A::Start | A::Handoff)
            && !self.permits_target(c, t)
        {
            return Err("请从原页面重新打开下载面板，确认来源和环境".into());
        }
        let env = c.b.env(scope.environment).ok_or("环境已移除")?;
        let revision = env.revision;
        let open = |s: &mut Shell, p: P, w: &mut Window, cx: &mut Cx| {
            s.enter_transfer(TOOL, Page::Downloads(p));
            s.for_shell(w, cx)
        };
        let notice = |s: &mut Shell, msg: &str| s.transfer_ui.set(TOOL, Tone::Good, msg);
        let row = |id| {
            c.transfers
                .jobs(scope)
                .iter()
                .find(|j| j.id == id)
                .ok_or_else(|| "请刷新任务列表".to_string())
        };
        match a {
            A::Organize(_)
            | A::LoadDefaults
            | A::ProposeDefaults
            | A::SaveDefaults
            | A::UndoDefaults
            | A::ResetDefaults
            | A::Folders
            | A::FolderPage(_)
            | A::RemoveFolder(_)
            | A::ConfirmFolders => return self.option_action(c, t, a, w, cx),
            A::Search | A::Filter(_) => {
                self.transfer_ui.jobs.query = self.text(field(4), cx).trim().to_lowercase();
                if let A::Filter(kind) = a {
                    self.transfer_ui.jobs.filter = kind
                }
                self.transfer_ui.jobs.offset = 0;
                self.transfer_ui.jobs.selected.clear();
            }
            A::Offset(offset) => {
                self.transfer_ui.jobs.offset = offset;
                self.reset_transfer_scroll(TOOL, 0.)
            }
            A::Select(id) => {
                row(id)?;
                let sel = &mut self.transfer_ui.jobs.selected;
                if !sel.remove(&id) {
                    sel.insert(id);
                }
            }
            A::SelectPage => {
                let state = &mut self.transfer_ui.jobs;
                let filtered = state.filtered(c.transfers.jobs(scope));
                let first = state.offset.min(filtered.len().saturating_sub(1) / SIZE) * SIZE;
                state
                    .selected
                    .extend(filtered.into_iter().skip(first).take(SIZE).map(|j| j.id));
            }
            A::ClearSelection => self.transfer_ui.jobs.selected.clear(),
            A::Threads(n) => self.transfer_ui.jobs.threads = n,
            A::Retries(n) => self.transfer_ui.jobs.retries = n,
            A::Concurrency(n) => self.transfer_ui.jobs.concurrency = Some(n),
            A::ApplyLimits => {
                let text = self.text(field(9), cx);
                let rate = if text.trim().is_empty() {
                    c.transfers.rate
                } else {
                    parse_kib(&text)?
                };
                let n = self
                    .transfer_ui
                    .jobs
                    .concurrency
                    .unwrap_or(c.transfers.concurrency);
                c.transfers.queue()?.limits(n, rate).map_err(detail)?;
                c.transfers.rate = rate;
                c.transfers.concurrency = n;
                self.transfer_ui.jobs.concurrency = None;
                notice(self, "本次运行的全局限制已生效");
            }
            A::Remember(which, on) => {
                let (url, name) = self.draft_fields(t, cx)?;
                let r = rule(which, &url, &name)?;
                let dir = PathBuf::from(self.text(field(3), cx).trim());
                let q = c.transfers.queue()?.clone();
                self.transfer_work(c, TOOL, t, move |_| {
                    let label = rule_label(&r);
                    q.remember(scope, r, on.then_some(dir.as_path()))
                        .map_err(detail)?;
                    Ok(Update::Completed(format!(
                        "{} · {label}",
                        if on {
                            "已记住目录"
                        } else {
                            "已移除目录规则"
                        }
                    )))
                })?
            }
            A::DiscardDraft => {
                self.transfer_ui.jobs.reset_authority();
                for id in [1, 2, 3, 10, 17] {
                    self.set(field(id), "", w, cx);
                }
                self.focus_field(field(1), false, w, cx);
            }
            A::FillName => {
                let value =
                    Request::suggested_name(self.text(field(1), cx).trim()).map_err(detail)?;
                self.set(field(2), value, w, cx)
            }
            A::ResolveFolder | A::Preview => {
                let mut r = self.public_request(c, t, cx, false)?;
                if a == A::ResolveFolder || r.directory.as_os_str().is_empty() {
                    let saved = c
                        .transfers
                        .queue()?
                        .destination(scope, &r.url, &r.name)
                        .map_err(detail)?;
                    let label = if let Some(saved) = saved {
                        r.directory = saved.directory;
                        rule_label(&saved.rule)
                    } else {
                        let (rule, _) = c.lab_download_rule(scope, &extension(&r.name));
                        r.directory = PathBuf::from(rule.ok_or("没有匹配的目录，请选择保存位置")?);
                        "个人规则指定的".to_string()
                    };
                    self.set(field(3), r.directory.display().to_string(), w, cx);
                    if a == A::ResolveFolder {
                        notice(self, &format!("采用{label}目录"));
                        return Ok(());
                    }
                }
                if !r.directory.is_absolute() {
                    return Err("请选择完整的本地目录".into());
                }
                r.organized_directory().map_err(detail)?;
                self.transfer_ui.jobs.preview = Some((r, revision));
                open(self, P::Preview, w, cx)
            }
            A::Start => {
                let (r, rev) = self
                    .transfer_ui
                    .jobs
                    .preview
                    .clone()
                    .ok_or("请重新核对下载")?;
                if r.scope != scope
                    || (r.tab, r.document) != (t.tab, t.document)
                    || rev != revision
                    || !env.ready()
                {
                    return Err("原线路或工作区已变化，请重新核对".into());
                }
                if let Some((target, url, name, _)) = &self.transfer_ui.jobs.controlled_draft
                    && (*target != t || *url != r.url || *name != r.name)
                {
                    return Err("受控草稿已变化，请回到原页面重新核对".into());
                }
                c.transfers.check_duplicate(scope, &r.url)?;
                let q = c.transfers.queue()?.clone();
                let proposal = match &self.transfer_ui.jobs.controlled_draft {
                    Some((_, _, _, super::resources::DraftKind::Agent(id))) => Some(*id),
                    _ => None,
                };
                self.transfer_work(c, TOOL, t, move |_| {
                    let ids = q.enqueue_approved(vec![r], Some(rev)).map_err(detail)?;
                    Ok(Update::Transfer(
                        json!({"did":"started","job":ids[0],"proposal":proposal}),
                    ))
                })?;
                // The immutable request retains its own identity for retry.
                // No editable field becomes a second way to use this draft.
                self.transfer_ui.jobs.controlled_draft = None;
            }
            A::Program(kind) => {
                if self.transfer_ui.jobs.kind != kind {
                    self.transfer_ui.jobs.kind = kind;
                    self.transfer_ui.jobs.detected = None;
                    self.set(field(8), "", w, cx);
                }
            }
            A::Detect => {
                let kind = self.transfer_ui.jobs.kind;
                self.transfer_ui.jobs.detected = None;
                self.transfer_work(c, TOOL, t, move |_| {
                    let path =
                        kind.detect().into_iter().next().ok_or(
                            "未在约定位置发现该程序，请手动选择已有安装文件或返回内置队列",
                        )?;
                    Ok(Update::Transfer(
                        json!({"did":"detected","kind":kind,"path":path}),
                    ))
                })?
            }
            A::UseDetected => {
                let p = self
                    .transfer_ui
                    .jobs
                    .detected
                    .as_ref()
                    .ok_or("请重新检查安装位置")?
                    .display()
                    .to_string();
                self.set(field(8), p, w, cx)
            }
            A::Prepare => {
                let req = self.public_request(c, t, cx, true)?;
                let q = c.transfers.queue()?.clone();
                let kind = self.transfer_ui.jobs.kind;
                let file = PathBuf::from(self.text(field(8), cx).trim());
                let slot = Arc::new(Mutex::new(None));
                self.transfer_ui.jobs.proposal = slot.clone();
                self.transfer_work(c, TOOL, t, move |_| {
                    let preview = q.external_preview(kind, file, req).map_err(detail)?;
                    *slot.lock().map_err(|_| "请重新检查程序")? = Some(preview);
                    Ok(Update::Transfer(json!({"did":"checked"})))
                })?
            }
            A::Handoff => {
                let q = c.transfers.queue()?.clone();
                if self.transfer_ui.page(TOOL) != Page::Downloads(P::ConfirmProgram) {
                    return Err("请先核对外部程序和参数".into());
                }
                if !env.ready() || !env.proxy.is_empty() {
                    return Err("线路已变化，请返回重新检查".into());
                }
                let preview = self
                    .transfer_ui
                    .jobs
                    .proposal
                    .lock()
                    .map_err(|_| "请重新检查程序")?
                    .take()
                    .ok_or("请重新检查程序")?;
                let url = preview
                    .arguments()
                    .iter()
                    .find(|s| s.starts_with("http://") || s.starts_with("https://"))
                    .ok_or("交接参数异常")?
                    .clone();
                if preview.scope() != scope {
                    return Err("工作区已变化".into());
                }
                c.transfers.check_duplicate(scope, &url)?;
                self.transfer_work(c, TOOL, t, move |_| {
                    let sent = q.handoff(preview, true).map_err(detail)?;
                    if !sent.handed_off {
                        return Err(format!(
                            "外部程序未接受任务，退出码 {}。请检查程序设置或使用内置下载。",
                            sent.exit_code.unwrap_or(-1)
                        ));
                    }
                    Ok(Update::Transfer(json!({"did":"sent","pid":sent.pid})))
                })?
            }
            A::ReleaseHandoff(ticket) => {
                if self.transfer_ui.page(TOOL) != Page::Downloads(P::ConfirmReceipt(ticket)) {
                    return Err("交接确认已失效".into());
                }
                c.transfers
                    .queue()?
                    .acknowledge_dispatch(scope, ticket)
                    .map_err(detail)?;
                self.leave_transfer(TOOL);
                notice(self, "已释放选定交接的防重记录，外部程序不受影响。")
            }
            A::Apply(..) | A::Batch(_) => {
                let (mut ids, cmd) = match a {
                    A::Apply(id, cmd) => (vec![id], cmd),
                    A::Batch(cmd) => (
                        self.transfer_ui.jobs.selected.iter().copied().collect(),
                        cmd,
                    ),
                    _ => unreachable!(),
                };
                if ids.is_empty() {
                    return Err("请先选择任务".into());
                }
                ids.sort_unstable();
                let mut names = Vec::new();
                let mut changed = false;
                for id in &ids {
                    let item = row(*id)?;
                    names.push(item.name.clone());
                    changed |= item.revision != revision;
                }
                let plan = Confirmation {
                    ids,
                    command: cmd,
                    revision,
                    names,
                };
                if plan.ids.len() > 1
                    || matches!(cmd, Command::Cancel | Command::Restart | Command::Forget)
                    || changed && matches!(cmd, Command::Resume | Command::Retry)
                {
                    self.transfer_ui.jobs.confirm = Some(plan);
                    open(self, P::Confirm, w, cx)
                } else {
                    self.submit_jobs(c, t, plan)?
                }
            }
            A::Confirm => {
                let plan = self
                    .transfer_ui
                    .jobs
                    .confirm
                    .take()
                    .ok_or("请重新确认任务")?;
                self.submit_jobs(c, t, plan)?
            }
            A::Copy(id, path) => {
                let job = row(id)?;
                let text = if path {
                    job.path.display().to_string()
                } else {
                    job.url.clone()
                };
                cx.write_to_clipboard(g::ClipboardItem::new_string(text));
                notice(self, "已复制")
            }
            A::Relink(id) => {
                let q = c.transfers.queue()?.clone();
                let file = PathBuf::from(self.text(field(16), cx).trim());
                self.transfer_work(c, TOOL, t, move |_| {
                    q.relink(scope, id, file).map_err(detail)?;
                    Ok(Update::Transfer(
                        json!({"did":"changed","message":"校验通过，已更新文件位置"}),
                    ))
                })?
            }
            A::Move(id) => {
                let j = row(id)?;
                self.transfer_ui.jobs.relocate = Some(Move {
                    job: id,
                    path: j.path.clone(),
                    restore: j.recovery_from.is_some(),
                });
                open(self, P::Recycle, w, cx)
            }
            A::Recover => {
                let q = c.transfers.queue()?.clone();
                let plan = self
                    .transfer_ui
                    .jobs
                    .relocate
                    .take()
                    .ok_or("请重新核对目标文件")?;
                self.transfer_work(c, TOOL, t, move |_| {
                    let path = q
                        .recycle(scope, plan.job, &plan.path, plan.restore)
                        .map_err(detail)?;
                    Ok(Update::Transfer(
                        json!({"did":"changed","message":format!("已移动到 {}",path.display())}),
                    ))
                })?
            }
            A::PrepareDrag(id) => self.prepare_drag(c, t, row(id)?, w, cx)?,
            A::Drag(_) => self.transfer_ui.set(
                TOOL,
                Tone::Subtle,
                "按住左键拖动即可复制，也可用键盘选择复制路径或定位文件",
            ),
            A::CancelDrag(_) => {
                self.transfer_ui.advance(TOOL);
                self.transfer_ui.set(TOOL, Tone::Subtle, "已取消拖动授权");
            }
            A::Verify(id) | A::Open(id) | A::Reveal(id) => {
                if self.transfer_ui.jobs.opening == Some(self.transfer_ui.stamp(TOOL))
                    || self.transfer_ui.pending.is_some()
                {
                    return Err("正在处理上一项，请稍后重试".into());
                }
                let q = c.transfers.queue()?.clone();
                let job = row(id)?;
                let path = job.path.clone();
                if a == A::Open(id) && (!permitted_open(&path) || job.recovery_from.is_some()) {
                    return Err("请在文件夹中核对该文件类型".into());
                }
                if a == A::Verify(id) {
                    self.transfer_work(c, TOOL, t, move |_| {
                        q.verify_download(scope, id).map_err(detail)?;
                        Ok(Update::Completed("本地文件长度和摘要与下载结果一致".into()))
                    })?
                } else {
                    self.transfer_ui.advance(TOOL);
                    self.transfer_ui.set(TOOL, Tone::Accent, "正在校验…");
                    let view = self.transfer_ui.page(TOOL);
                    let generation = self.transfer_ui.stamp(TOOL);
                    self.transfer_ui.jobs.opening = Some(generation);
                    let task = cx.background_executor().spawn(async move {
                        if a == A::Open(id) {
                            q.hold_download(scope, id, &path).map_err(detail)
                        } else {
                            q.hold_location(scope, id, &path).map_err(detail)
                        }
                    });
                    let surface = w.window_handle();
                    cx.spawn_in(w, async move |this, cx| {
                        let result = task.await;
                        let _ =
                            surface.update(cx, |_, w, cx| {
                                this.update(cx, |s, cx| {
                                    s.in_surface(w, cx, |s, _, cx| {
                                        if s.transfer_ui.jobs.opening != Some(generation) {
                                            return;
                                        }
                                        s.transfer_ui.jobs.opening = None;
                                        if !s.transfer_ui.ready(TOOL, t)
                                            || s.transfer_ui.stamp(TOOL) != generation
                                            || !s
                                                .shared
                                                .try_borrow()
                                                .is_ok_and(|c| s.transfer_owner_intact(&c, TOOL, t))
                                            || s.transfer_ui.page(TOOL) != view
                                            || s.visible_layer().is_none_or(|l| {
                                                l.target != t || l.what.tool() != Some(TOOL)
                                            })
                                        {
                                            return;
                                        }
                                        let result = result.and_then(|file| {
                                            let core =
                                                s.shared.try_borrow().map_err(|_| "请稍后重试")?;
                                            file.current(core.transfers.queue()?, scope, id)
                                                .map_err(detail)?;
                                            Ok(file)
                                        });
                                        match result {
                                Ok(file) => {
                                    if a == A::Open(id) {
                                        cx.open_with_system(file.path())
                                    } else {
                                        cx.reveal_path(file.path())
                                    }
                                    s.transfer_ui.set(
                                        TOOL,
                                        Tone::Good,
                                        if a == A::Open(id) {
                                            "已通过校验，已请求系统打开"
                                        } else {
                                            "已通过校验，已请求系统定位"
                                        },
                                    )
                                }
                                Err(err) => s.transfer_ui.set(
                                    TOOL,
                                    Tone::Warn,
                                    format!("无法核对文件。{err}。若文件已移动，可重新定位。"),
                                ),
                            }
                                        s.ui_dirty = true;
                                        cx.notify()
                                    })
                                })
                            });
                    })
                    .detach()
                }
            }
            A::Native(uid, cmd) => {
                let n = c.transfers.native_job(scope, uid)?;
                let action = match (cmd, n.phase) {
                    (Command::Pause, Phase::Running) if n.has_target() => {
                        zhi_engine::DownloadAction::Pause
                    }
                    (Command::Resume, Phase::Paused) if n.has_target() && env.ready() => {
                        zhi_engine::DownloadAction::Resume
                    }
                    (Command::Cancel, Phase::Running | Phase::Paused) => {
                        zhi_engine::DownloadAction::Cancel
                    }
                    _ => return Err("下载状态或线路已变，请重新核对".into()),
                };
                c.host.send(zhi_engine::Command::Download {
                    tab: n.tab,
                    id: n.id,
                    action,
                })?;
                if cmd == Command::Cancel {
                    self.leave_transfer(TOOL);
                }
                self.transfer_ui
                    .set(TOOL, Tone::Accent, "已请求网页引擎处理")
            }
            A::RevealNative(uid) => {
                let n = c.transfers.native_job(scope, uid)?;
                if !matches!(n.phase, Phase::Completed | Phase::Failed) {
                    return Err("网页下载尚未结束".into());
                }
                let p = n.path.as_ref().ok_or("找不到保存的位置")?;
                zhi_data::downloads::check_native_file(p).map_err(detail)?;
                cx.reveal_path(p)
            }
            A::ForgetNative(uid) => {
                let n = c.transfers.native_job(scope, uid)?;
                if !n.phase.finished() && n.phase != Phase::Failed {
                    return Err("请先等待网页下载结束".into());
                }
                c.transfers.native.retain(|j| j.uid != uid);
                self.leave_transfer(TOOL);
                notice(self, "显示记录已移除，文件保留")
            }
        }
        Ok(())
    }
    pub(super) fn download_result(
        &mut self,
        _c: &mut Core,
        _t: Target,
        update: &Update,
    ) -> Fallible<String> {
        let Update::Transfer(data) = update else {
            return Err("下载任务返回内容异常".into());
        };
        let page = self.transfer_ui.page(TOOL);
        let here = |p| page == Page::Downloads(p);
        match data["did"].as_str() {
            Some("defaults" | "folders") => self.option_result(data),
            Some("detected") => {
                if json!(self.transfer_ui.jobs.kind) != data["kind"] {
                    return Err("程序已切换，请重新检查".into());
                }
                self.transfer_ui.jobs.detected = data["path"].as_str().map(PathBuf::from);
                Ok("发现候选程序，请核对安装路径".into())
            }
            Some("checked") => {
                if here(P::External) {
                    self.enter_transfer(TOOL, Page::Downloads(P::ConfirmProgram))
                }
                Ok("程序已核对，尚未启动".into())
            }
            Some("started") => {
                if here(P::Preview) {
                    self.enter_transfer(TOOL, Page::Home)
                }
                self.transfer_ui.jobs.preview = None;
                Ok(format!("已加入队列 · #{}", number(&data["job"])))
            }
            Some("sent") => {
                if here(P::ConfirmProgram) {
                    self.leave_transfer(TOOL);
                }
                Ok(format!(
                    "已交接 · 进程 {}。下载结果请在外部程序中核对。",
                    number(&data["pid"])
                ))
            }
            Some("changed" | "jobs") => {
                self.transfer_ui.jobs.selected.clear();
                if data["forgot"] == true && here(P::Confirm) {
                    self.enter_transfer(TOOL, Page::Home)
                } else if matches!(
                    page,
                    Page::Downloads(P::Confirm | P::Recycle | P::Relink(_))
                ) {
                    self.leave_transfer(TOOL);
                }
                Ok(data["message"].as_str().unwrap_or_default().into())
            }
            _ => Err("请重新核对任务状态".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_handoff_needs_no_private_url() {
        let source = "https://files.test/plain.pdf";
        let expected: [u8; 32] = Sha256::digest(source.as_bytes()).into();
        let hex = format!("{:x}", Sha256::digest(source.as_bytes()));
        assert_eq!(native_fingerprint(&json!({"sha256":hex})), expected);
        assert_eq!(
            native_fingerprint(&json!({"sha256":hex,"url":"ignored"})),
            expected
        );
        assert_eq!(
            native_fingerprint(&json!({"sha256":"short","url":source})),
            expected
        );
        assert_eq!(native_fingerprint(&json!({"sha256":"错误"})), [0; 32]);
    }
}
