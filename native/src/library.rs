//! Local-only research. Every request and piece of editable text is tied to
//! its original scope. A DB response must not populate a different sheet.
use crate::{
    geometry::Rect,
    lab::recheck::{Review, Selection},
    model::*,
    navigation,
    panel::{Panel, Tone},
    prefs::Tool,
    runtime::{Core, Purpose},
    shell::{Cx, Shell},
    storage::{Response, Update},
    ui::{Field, Intent, Layer, Sheet},
};
use gpui::{ClipboardItem, Window};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use unicode_segmentation::UnicodeSegmentation;
use zhi_data::{
    Capture, Citation, CitationState, CopyInfo, DeletionPreview, Delta, Kind, Record, Reference,
    Scope, SharePreview, Store,
};
use zhi_engine::PageAction;
use zhi_intelligence::Target;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum View {
    Compose,
    Share(Id),
    Remove(Id),
    Explore,
    Edit(Id),
    Prior,
    Recent(Id),
    Export,
    Markdown(Id, Id),
    Recheck(Id, Id, Id),
}
impl View {
    pub fn title(&self) -> &'static str {
        match self {
            Self::Compose => "对照笔记",
            Self::Explore => "本地研究",
            Self::Edit(_) => "编辑资料",
            Self::Share(_) => "只交接选段",
            Self::Remove(_) => "核对影响范围",
            Self::Prior => "搜索历史版本",
            Self::Recent(_) => "版本对照",
            Self::Export => "导出资料",
            Self::Markdown(..) => "另存为 Markdown",
            Self::Recheck(..) => "复查这一条结论",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BookAction {
    Show(View),
    Toggle(Id),
    Cite(usize),
    CheckLine(Id, usize),
    Reask(Id, usize),
    PickLine(Id, Id, usize),
    BindLine(Id, usize),
    DoneLines,
    Commit,
    SaveCapture,
    ReadMode(u8),
    Font(ReaderChange),
    Csv(usize),
    Preview(Id),
    Share(Id),
    CopyRemoval(Id),
    Delete,
    Compare(Id, u64),
    History,
    Update(Id),
    Export,
    Rebuild,
    Capture,
    Link(usize),
    UseVersion,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReaderChange {
    Size(i16),
    Column(i16),
    Lines(i16),
    Face(usize),
    Tint(u8),
    Start,
}
use BookAction as A;
fn key(a: A) -> Intent {
    Intent::Book(a)
}
pub fn memo(t: Target) -> Field {
    Field::Memo(t)
}
fn scope(t: Target) -> Scope {
    Scope {
        workspace: t.workspace,
        environment: t.environment,
    }
}
struct Details {
    row: Record,
    citations: Vec<Citation>,
    attachment: Option<(u32, u32, u64)>,
}
struct Comparison {
    old: Record,
    current: Record,
    delta: Delta,
}
/// References point at a conclusion, never a generated bibliography label.
/// The digest covers exactly the trimmed text used by the save operation.
struct LineBindings {
    digest: [u8; 32],
    links: HashMap<(Id, Id), usize>,
    choosing: Option<(Id, Id, Id, usize)>,
}
impl LineBindings {
    fn new(text: &str) -> Self {
        Self {
            digest: Sha256::digest(text.trim().as_bytes()).into(),
            links: HashMap::new(),
            choosing: None,
        }
    }
    fn matches(&self, text: &str) -> bool {
        self.digest == <[u8; 32]>::from(Sha256::digest(text.trim().as_bytes()))
    }
    fn resolve(text: &str, selected: &[(Id, Id)], bound: Option<&Self>) -> Fallible<Vec<usize>> {
        if selected.is_empty() {
            return Err("请选择至少一份出处".into());
        }
        let lines = conclusions(text);
        if lines.is_empty() {
            return Err("请写下对照结论".into());
        }
        if lines.len() == 1 {
            return Ok(vec![lines[0].0; selected.len()]);
        }
        let bound = bound
            .filter(|v| v.matches(text))
            .ok_or("多行结论需要逐项关联出处。编辑过正文后请重新核对")?;
        selected
            .iter()
            .map(|id| {
                bound
                    .links
                    .get(id)
                    .copied()
                    .filter(|n| lines.binary_search_by_key(n, |(i, _)| *i).is_ok())
                    .ok_or_else(|| "每份出处都需要明确关联一行结论".into())
            })
            .collect()
    }
}
fn conclusions(text: &str) -> Vec<(usize, &str)> {
    text.trim()
        .lines()
        .enumerate()
        .filter(|(_, s)| !s.trim().is_empty())
        .collect()
}
pub(crate) fn bibliography(cite: &Citation) -> bool {
    cite.conclusion
        .strip_prefix('[')
        .and_then(|v| v.split_once("] "))
        .is_some_and(|(n, v)| {
            n.parse::<usize>().is_ok_and(|n| n != 0) && v == cite.title.replace(['\r', '\n'], " ")
        })
}
pub enum Report {
    Detail(Record, Vec<Citation>, Option<(u32, u32, u64)>),
    Shared(SharePreview, Target),
    Removal(DeletionPreview),
    Prior(Vec<Record>),
    Compare(Box<(Record, Record, Delta)>),
    Review(Box<Review>),
    Rechecked(Box<Selection>),
    Finished(String),
    Saved(Record),
    Deleted(Scope, Id, Vec<CopyInfo>),
    Exported(usize, String),
}
struct Approval {
    preview: SharePreview,
    target: Target,
    ticket: Id,
}

fn transfer_allowed(b: &Browser, target: Target, to: Scope) -> bool {
    scope(target).workspace != to.workspace
        && !b.scope_private(scope(target))
        && !b.scope_private(to)
        && b.resolve(target)
            .is_ok_and(|t| t.transient.is_none() && !t.act.restricted)
        && b.space(to.workspace)
            .is_some_and(|ws| ws.environment == to.environment)
}

fn removable_copy(b: &Browser, item: &CopyInfo) -> bool {
    !b.scope_private(item.scope)
        && b.space(item.scope.workspace)
            .is_some_and(|ws| ws.environment == item.scope.environment)
}

#[derive(Default)]
pub struct Library {
    pub capture: Option<Capture>,
    pub marks: HashMap<Target, (f32, Vec<usize>, u64)>,
    pub writing: HashMap<Id, (Field, String)>,
    requested: HashMap<Id, (Scope, Sheet)>,
    latest: Option<Id>,
    detail: Option<Details>,
    comparison: Option<Comparison>,
    review: Option<Box<Review>>,
    historical: Vec<Record>,
    share: Option<Approval>,
    remove_copies: Vec<CopyInfo>,
    deletion: Option<DeletionPreview>,
    selected: HashMap<Scope, Vec<(Id, Id)>>,
    bindings: HashMap<Scope, LineBindings>,
    editing: Option<Record>,
    busy: Option<Id>,
    error: String,
    submitted: Option<(String, Vec<(Id, Id)>)>,
}
impl Library {
    pub fn revoke_preview(&mut self) {
        if self.share.take().is_some() {
            self.error = "交接范围或选段已改变，请重新预览".into()
        }
        if self
            .latest
            .and_then(|k| self.requested.get(&k))
            .is_some_and(|(_, sheet)| matches!(sheet, Sheet::Study(View::Share(_))))
        {
            self.latest = None;
        }
    }
    pub fn managing(&self) -> bool {
        self.busy.is_some()
    }
    pub fn waiting(&self, id: Id) -> bool {
        self.requested.contains_key(&id)
    }
    pub fn forget(&mut self, scope: Scope, id: Id) {
        if self.review.as_ref().is_some_and(|v| v.affected(scope, id)) {
            self.review = None;
        }
        if let Some(v) = self.selected.get_mut(&scope) {
            if v.iter().any(|(i, _)| *i == id) {
                self.bindings.remove(&scope);
            }
            v.retain(|(i, _)| *i != id)
        }
        self.historical.retain(|r| r.scope != scope || r.id != id);
        if self.detail.as_ref().is_some_and(|v| {
            v.row.scope == scope
                && (v.row.id == id || v.citations.iter().any(|c| c.source == Some(id)))
        }) {
            self.detail = None;
        }
        if self
            .comparison
            .as_ref()
            .is_some_and(|d| d.current.scope == scope && d.current.id == id)
        {
            self.comparison = None
        }
        if self
            .share
            .as_ref()
            .is_some_and(|p| p.preview.from() == scope || p.preview.to() == scope)
        {
            self.share = None
        }
        if self.deletion.as_ref().is_some_and(|p| {
            p.source().scope == scope && p.source().id == id
                || p.copies().iter().any(|a| a.scope == scope && a.id == id)
        }) {
            self.deletion = None
        }
        if self
            .editing
            .as_ref()
            .is_some_and(|v| v.scope == scope && v.id == id)
        {
            self.editing = None
        }
    }
    pub fn forget_history(&mut self, scope: Scope) {
        self.historical
            .retain(|r| r.scope != scope || r.kind != Kind::History);
        if self
            .detail
            .as_ref()
            .is_some_and(|d| d.row.scope == scope && d.row.kind == Kind::History)
        {
            self.detail = None
        }
        if self
            .comparison
            .as_ref()
            .is_some_and(|d| d.current.scope == scope && d.current.kind == Kind::History)
        {
            self.comparison = None
        }
        if self
            .editing
            .as_ref()
            .is_some_and(|v| v.scope == scope && v.kind == Kind::History)
        {
            self.editing = None
        }
        if self
            .deletion
            .as_ref()
            .is_some_and(|p| p.source().scope == scope)
        {
            self.deletion = None
        }
    }
    pub fn contains(&self, s: Scope, id: Id) -> bool {
        self.selected
            .get(&s)
            .is_some_and(|v| v.iter().any(|(k, _)| *k == id))
    }
    fn count(&self, s: Scope) -> usize {
        self.selected.get(&s).map_or(0, Vec::len)
    }
}
fn checked(r: &Record) -> bool {
    !r.excluded
        && !r.private
        && matches!(r.kind, Kind::Excerpt | Kind::Source | Kind::Note)
        && !r.body.trim().is_empty()
}
fn detail(db: &Store, s: Scope, id: Id) -> zhi_data::Result<Report> {
    let row = db.get(s, id)?.ok_or(zhi_data::Error::Conflict)?;
    let cs = if row.kind == Kind::Note {
        db.citations(s, id)?
    } else {
        vec![]
    };
    let attachment = if matches!(row.kind, Kind::Note | Kind::Snapshot) {
        db.screenshot_info(s, id, row.version)?
            .map(|v| (v.width, v.height, v.bytes))
    } else {
        None
    };
    Ok(Report::Detail(row, cs, attachment))
}
fn error(e: zhi_data::Error) -> String {
    e.to_string()
}
fn share_error(error: zhi_data::Error) -> String {
    match error {
        zhi_data::Error::Denied => {
            "请确认双方均已开启选段交接。已排除站点、受保护内容和收到的摘录不能转交".into()
        }
        zhi_data::Error::Changed | zhi_data::Error::Conflict => {
            "资料或权限已改变，未交接。请重新打开原文并预览".into()
        }
        other => other.to_string(),
    }
}
impl Shell {
    pub(crate) fn local_job(
        &mut self,
        c: &mut Core,
        l: &Layer,
        write: bool,
        job: impl FnOnce(&mut Store) -> Fallible<Report> + Send + 'static,
    ) -> Fallible {
        let s = scope(l.target);
        if c.b.scope_private(s) {
            return Err("临时页面不读取或写入本机资料".into());
        }
        if write && self.books.busy.is_some() {
            return Err("正在处理上一次操作，请勿重复提交".into());
        }
        let op = c.ticket();
        c.store.run(self.id, op, move |db| {
            job(db).map(|v| Update::Study(Box::new(v)))
        })?;
        self.books.requested.insert(op, (s, l.what.clone()));
        if write {
            self.books.busy = Some(op)
        }
        self.books.latest = Some(op);
        self.books.error.clear();
        Ok(())
    }
    pub fn local_response(
        &mut self,
        c: &mut Core,
        res: Response,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let Some((s, original)) = self.books.requested.remove(&res.op) else {
            return Ok(());
        };
        let write = self.books.busy == Some(res.op);
        let submitted = if write {
            self.books.busy = None;
            self.books.submitted.take()
        } else {
            None
        };
        let current = self
            .pop()
            .is_some_and(|l| scope(l.target) == s && l.what == original)
            && self.books.latest == Some(res.op);
        if !current && !write {
            return Ok(());
        }
        let value = match res.result {
            Ok(Update::Study(v)) => *v,
            Err(e) => {
                if current {
                    self.books.error = e.clone();
                }
                return Err(e);
            }
            _ => return Err("本机资料操作返回错误，保留已有内容".into()),
        };
        match value {
            Report::Review(review) => {
                if self.visible_layer().is_some_and(|l| review.live(c, l)) {
                    self.books.review = Some(review);
                }
            }
            Report::Rechecked(selection) => {
                let review = self.books.review.as_ref().ok_or("出处已变化，请重新核对")?;
                if !self
                    .visible_layer()
                    .is_some_and(|l| selection.matches(c, l, review))
                {
                    return Err("所选段落或页面已变化，保留原笔记".into());
                }
                self.lab_reask(c, &selection, w, cx)?;
                self.books.review = None;
            }
            Report::Detail(row, citations, attachment) => {
                self.books.detail = Some(Details {
                    row,
                    citations,
                    attachment,
                })
            }
            Report::Shared(preview, target) => {
                let Sheet::Study(View::Share(id)) = original else {
                    return Ok(());
                };
                if !self.pop().is_some_and(|l| l.target == target)
                    || !transfer_allowed(&c.b, target, preview.to())
                    || !self.matches_quote(&preview, id, cx)
                {
                    self.books.error = "原页、身份或选段已变化，请重新预览".into();
                } else {
                    self.books.share = Some(Approval {
                        preview,
                        target,
                        ticket: res.op,
                    });
                }
            }
            Report::Removal(plan) => {
                self.books.remove_copies.clear();
                self.books.deletion = Some(plan)
            }
            Report::Prior(rows) => self.books.historical = rows,
            Report::Compare(pair) => {
                let (old, current, delta) = *pair;
                self.books.comparison = Some(Comparison {
                    old,
                    current,
                    delta,
                })
            }
            Report::Finished(text) => {
                if current && matches!(original, Sheet::Study(View::Share(_))) {
                    self.stack.pop();
                }
                self.say(text)
            }
            Report::Exported(n, path) => self.say(format!("已导出 {n} 项 · {path}")),
            Report::Saved(row) => {
                if row.kind == Kind::Note {
                    self.notebook.committed(&row)
                }
                if row.kind == Kind::Note && matches!(original, Sheet::Study(View::Compose)) {
                    let field = Field::CompareMemo(s.workspace, s.environment);
                    if let Some((text, refs)) = submitted {
                        if self.text(field, cx) == text {
                            self.set(field, "", w, cx);
                            if self.books.selected.get(&s) == Some(&refs) {
                                self.books.selected.remove(&s);
                                self.books.bindings.remove(&s);
                            }
                        } else {
                            self.say("先前提交的对照笔记已保存，新输入仍在草稿里");
                            return Ok(());
                        }
                    }
                }
                if current {
                    let mut layer = self.stack.pop().ok_or("已保存，请在资料库中查看")?;
                    layer.what = Sheet::Record(row.id);
                    layer.scroll = 0.;
                    self.books.detail = None;
                    let id = row.id;
                    self.local_job(c, &layer, false, move |db| detail(db, s, id).map_err(error))?;
                    self.stack.push(layer);
                }
                self.say("已保存，新记录和版本可在本机查看")
            }
            Report::Deleted(_, id, copies) => {
                self.books.forget(s, id);
                self.draft.rows.retain(|r| r.id != id);
                if current {
                    self.stack
                        .retain(|l| !matches!(l.what, Sheet::Study(_) | Sheet::Record(_)));
                    if let Some(l) = self.pop().cloned() {
                        self.search_rows(c, &l)?
                    }
                }
                if self.edits.contains_key(&Field::Detached(s, id)) {
                    self.say("原件已删除，尚未保存的改动保留在「笔记」草稿中")
                } else if copies.is_empty() {
                    self.say("已删除资料与派生索引，保留独立副本")
                } else {
                    self.say(format!("已删除原件及选中的 {} 份副本", copies.len()))
                }
            }
        }
        self.ui_dirty = true;
        Ok(())
    }
    pub fn local_open(
        &mut self,
        c: &mut Core,
        l: &Layer,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible<Option<Field>> {
        let s = scope(l.target);
        self.books.error.clear();
        if c.b.scope_private(s) {
            return Err("临时浏览环境不能读取普通资料".into());
        }
        match &l.what {
            Sheet::Record(id) => {
                let id = *id;
                self.books.detail = None;
                self.local_job(c, l, false, move |db| detail(db, s, id).map_err(error))?
            }
            Sheet::Study(view) => match *view {
                View::Recheck(note, version, cite) => {
                    self.books.review = None;
                    let target = l.target;
                    let ticket = c.ticket();
                    self.local_job(c, l, false, move |db| {
                        Review::read(db, ticket, target, note, version, cite).map(Report::Review)
                    })?;
                }
                View::Remove(id) => {
                    let row = self.local_record(s, id)?.clone();
                    self.books.deletion = None;
                    self.books.remove_copies.clear();
                    self.local_job(c, l, false, move |db| {
                        db.deletion_preview(s, id, row.version)
                            .map(Report::Removal)
                            .map_err(error)
                    })?
                }
                View::Share(id) => {
                    let row = self.local_record(s, id)?;
                    if !checked(row) {
                        return Err("只能交接自己选定的可读文字".into());
                    }
                    let text = if row.kind == Kind::Excerpt && row.body.chars().count() <= 2000 {
                        row.body.clone()
                    } else {
                        String::new()
                    };
                    self.books.revoke_preview();
                    self.books.error.clear();
                    self.set(Field::Quote, text, w, cx);
                    return Ok(Some(Field::Quote));
                }
                View::Compose => {
                    if self.books.count(s) == 0 {
                        return Err("请先选取一条摘录或笔记加入对照".into());
                    }
                    return Ok(Some(Field::CompareMemo(s.workspace, s.environment)));
                }
                View::Edit(id) => {
                    let row = self.local_record(s, id)?.clone();
                    self.set(Field::Title, row.title.clone(), w, cx);
                    self.set(Field::Folder, row.folder.clone(), w, cx);
                    self.set(Field::Url, row.url.clone(), w, cx);
                    let f = if row.kind == Kind::Bookmark {
                        Field::Title
                    } else {
                        Field::NoteEdit(s, id)
                    };
                    if row.kind == Kind::Note {
                        if !self.edits.contains_key(&f) || self.notebook.clean(f, &self.text(f, cx))
                        {
                            self.set(f, row.body.clone(), w, cx);
                            self.notebook.forget(f)
                        }
                        self.notebook.original(&row)
                    }
                    self.books.editing = Some(row);
                    return Ok(Some(f));
                }
                View::Prior => {
                    self.books.historical.clear();
                    self.set(Field::Query, self.draft.query.clone(), w, cx);
                    return Ok(Some(Field::Query));
                }
                View::Recent(_) => self.books.comparison = None,
                View::Markdown(id, v) => {
                    let path = c
                        .root
                        .join("Exports")
                        .join(format!("note-{id}-v{v}-{}.md", now()));
                    self.set(Field::Transfer(25), path.to_string_lossy(), w, cx);
                    return Ok(Some(Field::Transfer(25)));
                }
                View::Explore => {}
                View::Export => {
                    let path = c.root.join("Exports").join(format!(
                        "workspace-{}-{}.json",
                        s.workspace,
                        now()
                    ));
                    self.set(Field::Path, path.to_string_lossy(), w, cx);
                    return Ok(Some(Field::Path));
                }
            },
            _ => {}
        }
        Ok(None)
    }
    pub fn local_record(&self, s: Scope, id: Id) -> Fallible<&Record> {
        self.books
            .detail
            .as_ref()
            .map(|v| &v.row)
            .filter(|r| r.scope == s && r.id == id)
            .or_else(|| self.draft.rows.iter().find(|r| r.scope == s && r.id == id))
            .ok_or_else(|| "记录已更新，请重新打开".into())
    }

    fn matches_quote(&self, preview: &SharePreview, id: Id, cx: &gpui::App) -> bool {
        let Ok(row) = self.local_record(preview.from(), id) else {
            return false;
        };
        let Some(editor) = self.edits.get(&Field::Quote) else {
            return false;
        };
        let editor = editor.read(cx);
        !editor.composing() && preview.matches(row, editor.value())
    }

    pub fn quote_changed(&mut self, cx: &gpui::App) {
        if let Some(approval) = &self.books.share
            && !self.pop().is_some_and(|l| {
                matches!(l.what,
                    Sheet::Study(View::Share(id)) if l.target==approval.target &&
                    self.matches_quote(&approval.preview,id,cx))
            })
        {
            self.books.revoke_preview();
        }
    }

    pub fn book_action(
        &mut self,
        c: &mut Core,
        a: BookAction,
        r: Rect,
        d: u8,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let l = self.visible_layer().cloned().ok_or("原资料面板已关闭")?;
        let s = scope(l.target);
        let action = key(a.clone());
        if c.b.scope_private(s)
            && !matches!(
                a,
                A::ReadMode(_) | A::Font(_) | A::Capture | A::Csv(_) | A::Link(_)
            )
        {
            return Err("临时网页不支持本机资料操作".into());
        }
        match a {
            A::Show(view) => return self.show(c, Sheet::Study(view), action, r, d, w, cx),
            A::Toggle(id) => {
                let row = self.local_record(s, id)?;
                if !checked(row) {
                    return Err("这条资料没有可供引用的正文".into());
                }
                let version = row.version;
                self.books.bindings.remove(&s);
                let set = self.books.selected.entry(s).or_default();
                if set.iter().any(|(k, _)| *k == id) {
                    set.retain(|(k, _)| *k != id)
                } else {
                    if set.len() >= 100 {
                        return Err("单份对照笔记最多可引用 100 项".into());
                    }
                    set.push((id, version))
                }
            }
            A::PickLine(id, version, page) => {
                if l.what != Sheet::Study(View::Compose)
                    || self.books.busy.is_some()
                    || !self
                        .books
                        .selected
                        .get(&s)
                        .is_some_and(|v| v.contains(&(id, version)))
                {
                    return Err("出处已更改，请重新核对".into());
                }
                let text = self.text(Field::CompareMemo(s.workspace, s.environment), cx);
                if conclusions(&text).len() <= 1 {
                    return Err("一行结论会自动关联全部出处".into());
                }
                let binding = self
                    .books
                    .bindings
                    .entry(s)
                    .or_insert_with(|| LineBindings::new(&text));
                if !binding.matches(&text) {
                    *binding = LineBindings::new(&text)
                }
                binding.choosing = Some((c.ticket(), id, version, page));
            }
            A::BindLine(ticket, line) => {
                let text = self.text(Field::CompareMemo(s.workspace, s.environment), cx);
                let binding = self
                    .books
                    .bindings
                    .get_mut(&s)
                    .filter(|b| b.matches(&text))
                    .ok_or("结论已编辑，请重新选择")?;
                let (_, id, version, _) = binding
                    .choosing
                    .filter(|(t, ..)| *t == ticket)
                    .ok_or("请先指定出处")?;
                if l.what != Sheet::Study(View::Compose)
                    || self.books.busy.is_some()
                    || !self
                        .books
                        .selected
                        .get(&s)
                        .is_some_and(|v| v.contains(&(id, version)))
                    || !conclusions(&text).iter().any(|(i, _)| *i == line)
                {
                    return Err("出处或结论已变化，请重新核对".into());
                }
                binding.links.insert((id, version), line);
                binding.choosing = None;
            }
            A::DoneLines => {
                if let Some(b) = self.books.bindings.get_mut(&s) {
                    b.choosing = None
                }
            }
            A::CheckLine(ticket, pos) => {
                self.books
                    .review
                    .as_mut()
                    .ok_or("请重新核对原出处")?
                    .choose(c, &l, ticket, pos)?;
            }
            A::Reask(ticket, pos) => {
                let item = self
                    .books
                    .review
                    .as_ref()
                    .ok_or("请重新核对原出处")?
                    .select(c, &l, ticket, pos)?;
                self.local_job(c, &l, false, move |db| {
                    item.revalidate(db).map(Report::Rechecked)
                })?;
            }
            A::Cite(index) => {
                let cite = self
                    .books
                    .detail
                    .as_ref()
                    .filter(|v| v.row.scope == s)
                    .and_then(|v| v.citations.get(index))
                    .ok_or("引用已更新")?
                    .clone();
                let source = cite.source.ok_or("原资料已移除")?;
                if cite.url.is_empty() {
                    return self.show(c, Sheet::Record(source), action, r, d, w, cx);
                }
                self.follow_source(c, l.target, &cite.url, cite.quote, 0)?;
            }
            A::Commit => {
                if l.what != Sheet::Study(View::Compose) {
                    return Err("请先打开对照笔记".into());
                }
                let selected = self.books.selected.get(&s).cloned().unwrap_or_default();
                let conclusion = self.text(Field::CompareMemo(s.workspace, s.environment), cx);
                let lines =
                    LineBindings::resolve(&conclusion, &selected, self.books.bindings.get(&s))?;
                let submitted = (conclusion.clone(), selected.clone());
                self.local_job(c, &l, true, move |db| {
                    let mut text = conclusion.trim().to_owned();
                    let title = text
                        .lines()
                        .next()
                        .unwrap_or("对照笔记")
                        .chars()
                        .take(72)
                        .collect::<String>();
                    let mut refs = vec![];
                    for (n, (id, version)) in selected.into_iter().enumerate() {
                        let source = db
                            .get(s, id)
                            .map_err(error)?
                            .filter(|r| r.version == version && checked(r))
                            .ok_or("来源已变更或被移除，请重新选取")?;
                        let quote = source.body.trim().chars().take(1200).collect::<String>();
                        let line = lines[n];
                        text.push_str(&format!(
                            "\n[{}] {}",
                            n + 1,
                            source.title.replace(['\n', '\r'], " ")
                        ));
                        refs.push(Reference {
                            source: id,
                            version,
                            line,
                            quote,
                            occurrence: 0,
                        });
                    }
                    db.compose_note(s, &title, &text, &refs)
                        .map(Report::Saved)
                        .map_err(error)
                })?;
                self.books.submitted = Some(submitted)
            }
            A::SaveCapture => {
                let target = c.b.resolve(l.target)?;
                let cap = self.books.capture.as_ref().ok_or("请重新读取网页")?;
                cap.verify(s, target.id, target.act.doc).map_err(error)?;
                if cap.url != target.url {
                    return Err("页面位置已变化，请重新读取网页".into());
                }
                let row = cap.source().map_err(error)?;
                c.save(self.id, row)?;
            }
            A::Capture => {
                self.books.capture = None;
                c.page(self.id, l.target, PageAction::Capture, Purpose::Read, 0)?;
            }
            A::ReadMode(n) => {
                if l.mode == 0 {
                    self.remember_reading(&l)
                }
                self.execute(c, Intent::Mode(n as usize), r, d, w, cx)?;
                if n == 0
                    && let Some(cap) = &self.books.capture
                {
                    self.resume_reading(l.target, read_key(&cap.text))
                }
            }
            A::Font(change) => {
                use ReaderChange::*;
                if l.what != Sheet::Tool(Tool::Read) {
                    return Err("阅读视图已收起".into());
                }
                let p = &mut c.b.prefs;
                match change {
                    Face(v) if v < crate::prefs::FONTS.len() => p.reader_font = v,
                    Size(delta) => {
                        p.reader_size = p.reader_size.saturating_add_signed(delta).clamp(12, 36)
                    }
                    Column(delta) => {
                        p.reader_width =
                            p.reader_width.saturating_add_signed(delta).clamp(300, 1280)
                    }
                    Lines(delta) => {
                        p.line_height = p.line_height.saturating_add_signed(delta).clamp(130, 250)
                    }
                    Tint(n) if n <= 3 => p.reader_tint = n,
                    Start => {
                        self.books.marks.remove(&l.target);
                        if let Some(active) = self
                            .stack
                            .last_mut()
                            .or_else(|| self.dock.as_mut().map(|v| &mut v.1))
                        {
                            active.board = Default::default();
                            active.scroll = 0.;
                            active.mode = 0
                        }
                    }
                    _ => return Err("请重新选择合适的排版".into()),
                }
                c.changed();
            }
            A::Csv(n) | A::Link(n) => {
                let cap = self.books.capture.as_ref().ok_or("网页内容已过期")?;
                cap.verify(s, l.target.tab, l.target.document)
                    .map_err(error)?;
                if matches!(a, A::Csv(_)) {
                    cx.write_to_clipboard(ClipboardItem::new_string(cap.csv(n).map_err(error)?));
                    self.say("已复制 CSV")
                } else {
                    let url = cap.links.get(n).ok_or("该链接已变化")?.url.clone();
                    return self.execute(c, Intent::Navigate(url, true), r, d, w, cx);
                }
            }
            A::Preview(dest) => {
                let Sheet::Study(View::Share(id)) = l.what else {
                    return Err("请重新选择出处".into());
                };
                let env = c.b.space(dest).ok_or("目标已移除")?.environment;
                let to = Scope {
                    workspace: dest,
                    environment: env,
                };
                let target = l.target;
                self.books.revoke_preview();
                let allowed = transfer_allowed(&c.b, target, to);
                if !allowed {
                    return Err("原页或目标身份已变化。请在普通工作区重新选择".into());
                }
                if self
                    .edits
                    .get(&Field::Quote)
                    .is_some_and(|e| e.read(cx).composing())
                {
                    return Err("请先完成选段输入再预览".into());
                }
                let row = self.local_record(s, id)?;
                let text = self.text(Field::Quote, cx);
                if text.trim().is_empty()
                    || text.chars().count() > 4000
                    || !row.body.contains(&text)
                {
                    return Err("请选择原文中连续的 1 至 4,000 字".into());
                }
                let input = Reference {
                    source: id,
                    version: row.version,
                    line: 0,
                    quote: text,
                    occurrence: 0,
                };
                self.local_job(c, &l, false, move |db| {
                    db.preview_share(s, to, &input, allowed)
                        .map(|p| Report::Shared(p, target))
                        .map_err(share_error)
                })?
            }
            A::Share(ticket) => {
                let Sheet::Study(View::Share(id)) = l.what else {
                    return Err("请重新选择出处与选段".into());
                };
                let approval = self.books.share.take().ok_or("请先预览实际交接内容")?;
                let proposal = approval.preview;
                let to = proposal.to();
                let allowed = transfer_allowed(&c.b, l.target, to);
                let approved = approval.ticket == ticket
                    && l.target == approval.target
                    && proposal.from() == s
                    && self.matches_quote(&proposal, id, cx);
                if !allowed || !approved {
                    return Err("原页、身份或选段有变化，未交接。请重新预览".into());
                }
                self.local_job(c, &l, true, move |db| {
                    db.confirm_share(proposal, to, allowed, approved)
                        .map(|_| {
                            Report::Finished("选段已复制到目标资料库，未附带网址与其他原文".into())
                        })
                        .map_err(share_error)
                })?;
            }
            A::CopyRemoval(id) => {
                let plan = self.books.deletion.as_ref().ok_or("请重新核对原件")?;
                let item = plan
                    .copies()
                    .iter()
                    .find(|p| p.id == id)
                    .ok_or("副本已变化")?;
                if plan.source().scope != s
                    || l.what != Sheet::Study(View::Remove(plan.source().id))
                    || !removable_copy(&c.b, item)
                {
                    return Err("副本所属身份已变化，无法一起清除".into());
                }
                let list = &mut self.books.remove_copies;
                if list.contains(item) {
                    list.retain(|v| v != item);
                } else {
                    list.push(item.clone());
                }
            }
            A::Delete => {
                let plan = self
                    .books
                    .deletion
                    .take()
                    .ok_or("资料或关联记录已变，请重新核对")?;
                let id = plan.source().id;
                if plan.source().scope != s || l.what != Sheet::Study(View::Remove(id)) {
                    return Err("删除范围已变化".into());
                }
                let copies = std::mem::take(&mut self.books.remove_copies);
                if copies
                    .iter()
                    .any(|v| !plan.copies().contains(v) || !removable_copy(&c.b, v))
                {
                    return Err("副本或身份已变化，未清除任何资料。请重新核对".into());
                }
                self.local_job(c, &l, true, move |db| {
                    db.apply_deletion(plan, &copies)
                        .map(|_| Report::Deleted(s, id, copies))
                        .map_err(error)
                })?
            }
            A::Compare(id, version) => {
                if l.what != Sheet::Study(View::Recent(id)) {
                    self.show(c, Sheet::Study(View::Recent(id)), action, r, d, w, cx)?;
                }
                let target = self.pop().cloned().ok_or("原面板已关闭")?;
                self.local_job(c, &target, false, move |db| {
                    let current = db.get(s, id).map_err(error)?.ok_or("原资料已移除")?;
                    let old = db
                        .version(s, id, version)
                        .map_err(error)?
                        .ok_or("历史版本已移除")?;
                    let delta = Delta::between(&old, &current);
                    Ok(Report::Compare(Box::new((old, current, delta))))
                })?
            }
            A::History => {
                let q = self.text(Field::Query, cx);
                self.local_job(c, &l, false, move |db| {
                    let items = db.prior_matches(s, &q, 80).map_err(error)?;
                    let mut records = vec![];
                    for (id, ver) in items {
                        if let Some(row) = db.version(s, id, ver).map_err(error)? {
                            records.push(row)
                        }
                    }
                    Ok(Report::Prior(records))
                })?
            }
            A::Update(id) => {
                let mut row = self
                    .books
                    .editing
                    .clone()
                    .filter(|row| {
                        row.id == id
                            && row.scope == s
                            && matches!(row.kind, Kind::Note | Kind::Bookmark)
                    })
                    .ok_or("编辑对象已改变")?;
                row.title = self.text(Field::Title, cx);
                row.folder = self.text(Field::Folder, cx);
                if row.title.trim().is_empty() {
                    return Err("请先输入标题".into());
                }
                if row.kind == Kind::Bookmark {
                    row.url = navigation::checked_web(self.text(Field::Url, cx).trim())?;
                    if !persistable_url(&row.url) {
                        return Err("含临时凭据的链接不能写入书签".into());
                    }
                } else {
                    if self.notebook.version(s, id) != Some(row.version) {
                        return Err("笔记在另一窗口中更新。请先把草稿另存，再打开新版本".into());
                    }
                    row.body = self.text(Field::NoteEdit(s, id), cx);
                    if row.body.trim().is_empty() {
                        return Err("请写入笔记内容".into());
                    }
                }
                self.local_job(c, &l, true, move |db| {
                    db.save(&row).map(Report::Saved).map_err(error)
                })?;
            }
            A::Export => {
                let path = std::path::PathBuf::from(self.text(Field::Path, cx).trim());
                let default = c.root.join("Exports");
                if !path.is_absolute()
                    || path.to_string_lossy().starts_with(r"\\")
                    || !path
                        .extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("json"))
                {
                    return Err("请选择本地 .json 文件，已有文件保留".into());
                }
                self.local_job(c, &l, true, move |db| {
                    if path.parent() == Some(default.as_path()) {
                        std::fs::create_dir_all(&default).map_err(|e| e.to_string())?
                    }
                    let n = db.export(s, &path).map_err(error)?;
                    Ok(Report::Exported(n, path.to_string_lossy().to_string()))
                })?;
            }
            A::Rebuild => self.local_job(c, &l, true, move |db| {
                db.rebuild_index()
                    .map(|_| Report::Finished("本机全文索引已重建".into()))
                    .map_err(error)
            })?,
            A::UseVersion => {
                let old = &self
                    .books
                    .comparison
                    .as_ref()
                    .filter(|v| v.old.scope == s && v.old.kind == Kind::Note)
                    .ok_or("只能保存旧笔记的独立副本")?
                    .old;
                let (id, version) = (old.id, old.version);
                self.local_job(c, &l, true, move |db| {
                    let mut row = db
                        .version(s, id, version)
                        .map_err(error)?
                        .filter(|v| {
                            v.kind == Kind::Note
                                && v.scope == s
                                && v.id == id
                                && v.version == version
                        })
                        .ok_or("此版本已不存在，未创建副本")?;
                    row.title = format!("{} · 历史副本 v{}", row.title, row.version);
                    row.id = 0;
                    row.version = 0;
                    row.created_ms = 0;
                    row.updated_ms = 0;
                    db.save(&row).map(Report::Saved).map_err(error)
                })?
            }
        }
        Ok(())
    }
    pub fn follow_source(
        &mut self,
        c: &mut Core,
        target: Target,
        url: &str,
        text: String,
        scroll: i32,
    ) -> Fallible {
        let s = scope(target);
        c.b.resolve(target)?;
        if url.is_empty() || !persistable_url(url) || c.b.scope_private(s) {
            return Err("此来源没有可返回的安全网址".into());
        }
        let here =
            c.b.tabs
                .iter()
                .filter(|t| t.scope() == s && t.url == url)
                .max_by_key(|t| (t.id == target.tab, t.last_used))
                .map(|t| t.id);
        let id = if let Some(id) = here {
            c.b.activate(id)?;
            id
        } else {
            c.b.open(s.workspace, url, Some(target.tab), false, true)?
        };
        self.ws = s.workspace;
        self.stack.clear();
        c.changed();
        let t = c.b.tab(id).unwrap();
        if !t.internal() && (scroll > 0 || !text.is_empty()) {
            if t.act.doc != 0 && !t.act.loading {
                let purpose = if text.is_empty() {
                    Purpose::ResumeScroll
                } else {
                    Purpose::Locate
                };
                c.page(
                    self.id,
                    t.target(),
                    PageAction::Locate { text, scroll },
                    purpose,
                    0,
                )?;
            } else {
                self.pending_scroll
                    .insert(id, (url.to_string(), text, scroll));
            }
        }
        Ok(())
    }

    pub fn local_toolbar(&self, l: &Layer, m: &mut Panel) {
        let n = self.books.count(scope(l.target));
        m.keys([
            ("本地研究", key(A::Show(View::Explore)), false),
            ("查旧版本", key(A::Show(View::Prior)), false),
            ("导出", key(A::Show(View::Export)), false),
        ]);
        if n > 0 {
            m.button(
                "≋",
                "整理对照笔记",
                format!("已选 {n} 项"),
                key(A::Show(View::Compose)),
            )
        }
    }
    pub fn local_panel(&self, c: &Core, l: &Layer, m: &mut Panel, cx: &Cx) {
        let books = &self.books;
        let s = scope(l.target);
        if c.b.scope_private(s) {
            m.status("临时环境中不可用", Tone::Warn);
            return;
        }
        if !books.error.is_empty() {
            m.explain(&books.error, Tone::Warn)
        }
        if books.busy.is_some() {
            m.status("正在写入…", Tone::Accent)
        }
        match &l.what {
            Sheet::Record(id) => {
                let Some(det) = books
                    .detail
                    .as_ref()
                    .filter(|d| d.row.id == *id && d.row.scope == s)
                else {
                    if books
                        .requested
                        .values()
                        .any(|(scope, what)| *scope == s && *what == l.what)
                    {
                        m.label("正在读取本机资料…")
                    } else {
                        m.status("资料或引用已更新，请重新打开。", Tone::Warn);
                        m.key("回到资料库", Intent::Tool(Tool::Library))
                    }
                    return;
                };
                let r = &det.row;
                m.title = r.title.clone();
                m.badge = format!("v{}", r.version);
                if !r.url.is_empty() {
                    m.button(
                        "↗",
                        "返回出处",
                        navigation::host(&r.url),
                        Intent::Visit(*id),
                    )
                }
                if !r.folder.is_empty() {
                    m.label(format!("文件夹  ·  {}", r.folder))
                }
                if let Some((width, height, bytes)) = det.attachment {
                    m.button(
                        "▣",
                        format!("查看附件 · {} × {}", width, height),
                        format!("{} KB", bytes.div_ceil(1024)),
                        Intent::Screen(crate::screen::Op::Attachment(*id, r.version)),
                    );
                    if self.studio.loading_attachment() {
                        m.status("正在核对附件版本并读取图片…", Tone::Accent)
                    }
                    m.explain("截图不会随文字摘录、交接和 Markdown 导出。", Tone::Subtle)
                }
                if matches!(r.kind, Kind::Note | Kind::Bookmark) {
                    m.key("编辑", key(A::Show(View::Edit(*id))))
                }
                if checked(r) {
                    let on = books.contains(s, *id);
                    m.keys([
                        (
                            if on { "移出对照" } else { "加入对照" },
                            key(A::Toggle(*id)),
                            on,
                        ),
                        ("交接选段", key(A::Show(View::Share(*id))), false),
                    ]);
                    if books.count(s) > 0 {
                        m.button(
                            "≋",
                            "写对照笔记",
                            format!("{} 个来源", books.count(s)),
                            key(A::Show(View::Compose)),
                        )
                    }
                }
                if r.version > 1 {
                    m.button(
                        "◴",
                        "比较上个版本",
                        format!("v{} → v{}", r.version - 1, r.version),
                        key(A::Compare(*id, r.version - 1)),
                    )
                }
                if !r.body.is_empty() {
                    m.paragraph(&r.body);
                    m.key("复制正文", Intent::Copy(r.body.clone()));
                    m.key("另存为 Markdown", crate::transfer::markdown(r))
                }
                if !det.citations.is_empty() {
                    m.section("引文与出处")
                }
                for (i, refe) in det.citations.iter().enumerate() {
                    let state = match refe.state {
                        CitationState::Current => "原文一致",
                        CitationState::Moved => "段落移动",
                        CitationState::Changed => "原文已变化",
                        CitationState::Ambiguous => "多处匹配",
                        CitationState::Missing => "原资料已移除",
                    };
                    if refe.source.is_none() {
                        m.label(state);
                        continue;
                    }
                    m.button(
                        "↗",
                        format!("[{}] {}", i + 1, refe.title),
                        format!("v{} · 第 {} 行", refe.version, refe.old_line + 1),
                        key(A::Cite(i)),
                    );
                    if refe.state != CitationState::Current {
                        m.status(state, Tone::Warn)
                    }
                    m.explain(&refe.quote, Tone::Subtle);
                    if bibliography(refe) {
                        m.label("早期笔记只关联了书目，无法判断对应结论");
                    } else if refe.conclusion_changed {
                        m.status("这条结论编辑后需要重新核对", Tone::Warn)
                    } else {
                        m.label(format!("对应结论 · 第 {} 行", refe.line + 1));
                        m.explain(&refe.conclusion, Tone::Subtle);
                    }
                    if !bibliography(refe)
                        && !refe.conclusion_changed
                        && refe.state == CitationState::Changed
                    {
                        m.key(
                            "只复查这项变化",
                            key(A::Show(View::Recheck(r.id, r.version, refe.id))),
                        );
                    }
                }
                m.danger("删除资料…", key(A::Show(View::Remove(*id))));
            }
            Sheet::Study(v) => match v {
                View::Recheck(..) => {
                    if let Some(review) = books.review.as_ref().filter(|r| r.live(c, l)) {
                        review.panel(m)
                    } else if books
                        .requested
                        .values()
                        .any(|(scope, what)| *scope == s && *what == l.what)
                    {
                        m.label("正在核对原结论和两版出处…")
                    } else {
                        m.status("本次对照不可用，原笔记保持不变", Tone::Warn);
                        m.key("返回笔记", Intent::Back)
                    }
                }
                View::Markdown(id, v) => self.markdown_panel(c, l, m, *id, *v),
                View::Compose => {
                    let selected = books.selected.get(&s).map(Vec::as_slice).unwrap_or(&[]);
                    m.explain(
                        "在本机保存结论和逐项出处。每项引用前 1,200 字，原文仍可查看。",
                        Tone::Subtle,
                    );
                    m.input(Field::CompareMemo(s.workspace, s.environment));
                    let text = self.text(Field::CompareMemo(s.workspace, s.environment), cx);
                    let lines = conclusions(&text);
                    let bound = books.bindings.get(&s).filter(|v| v.matches(&text));
                    if lines.len() > 1 {
                        m.label("每份出处选一行结论。编辑正文后需要重新关联。")
                    } else {
                        m.label("单行结论自动关联所选出处")
                    }
                    m.action("保存对照笔记", key(A::Commit));
                    for (n, (id, version)) in selected.iter().enumerate() {
                        let label = self
                            .draft
                            .rows
                            .iter()
                            .find(|r| r.scope == s && r.id == *id)
                            .map(|r| r.title.clone())
                            .unwrap_or_else(|| format!("资料 {id}"));
                        m.button(
                            &(n + 1).to_string(),
                            label,
                            format!("v{version}"),
                            Intent::RecordOpen(*id),
                        );
                        if lines.len() <= 1 {
                            continue;
                        }
                        let pick = |page| key(A::PickLine(*id, *version, page));
                        let attached = bound.and_then(|b| b.links.get(&(*id, *version))).copied();
                        let label = attached.map_or_else(
                            || "选择对应结论".into(),
                            |i| format!("已关联第 {} 行 · 更改", i + 1),
                        );
                        if let Some((ticket, _, _, page)) = bound
                            .and_then(|b| b.choosing)
                            .filter(|(_, r, v, _)| r == id && v == version)
                        {
                            const STEP: usize = 6;
                            let pages = lines.len().div_ceil(STEP);
                            let page = page.min(pages - 1);
                            if pages > 1 {
                                m.keys([
                                    ("上一组", pick(page.saturating_sub(1)), false),
                                    ("下一组", pick((page + 1).min(pages - 1)), false),
                                ]);
                            }
                            for &(i, text) in lines.iter().skip(page * STEP).take(STEP) {
                                m.button(
                                    if Some(i) == attached { "✓" } else { "○" },
                                    text.chars().take(64).collect::<String>(),
                                    format!("第 {} 行", i + 1),
                                    key(A::BindLine(ticket, i)),
                                );
                            }
                            m.key("收起结论", key(A::DoneLines))
                        } else {
                            m.key(&label, pick(0))
                        }
                    }
                }
                View::Explore => {
                    m.status("仅查本机  ·  不调用模型", Tone::Good);
                    m.explain(
                        "打开笔记或摘录后点「加入对照」。整理完成后可逐条跳回原文。",
                        Tone::Subtle,
                    );
                    m.keys([
                        ("本机笔记", Intent::Tool(Tool::Note), false),
                        ("资料库", Intent::Tool(Tool::Library), false),
                    ]);
                    if books.count(s) > 0 {
                        m.action("整理已选资料", key(A::Show(View::Compose)))
                    }
                    m.key("重建全文索引", key(A::Rebuild))
                }
                View::Share(id) => {
                    m.explain(
                        "只复制核对后的文字。不会附上网址、身份、登录与未选中的原文。",
                        Tone::Subtle,
                    );
                    m.input(Field::Quote);
                    if let Some(a) = &books.share {
                        let to = a.preview.to();
                        if a.target == l.target
                            && a.preview.from() == s
                            && transfer_allowed(&c.b, l.target, to)
                        {
                            m.section(format!("交接给 {} 的文字", c.b.project_label(to.workspace)));
                            m.label(format!("接收身份 · {}", c.b.identity_label(to.environment)));
                            m.paragraph(a.preview.text());
                            m.action("确认复制这段文字", key(A::Share(a.ticket)));
                        } else {
                            m.status("来源或接收身份已改变，请重新预览", Tone::Warn)
                        }
                    }
                    m.section("选择目标并预览");
                    for w in c.b.workspaces.iter().filter(|w| {
                        w.id != s.workspace && c.b.env(w.environment).is_some_and(|e| !e.private)
                    }) {
                        m.button(
                            &w.icon,
                            c.b.project_label(w.id),
                            format!("预览 · {}", c.b.identity_label(w.environment)),
                            key(A::Preview(w.id)),
                        )
                    }
                    if let Ok(row) = self.local_record(s, *id) {
                        m.section("原文");
                        m.paragraph(&row.body)
                    }
                }
                View::Remove(id) => {
                    if let Some(plan) = books
                        .deletion
                        .as_ref()
                        .filter(|p| p.source().id == *id && p.source().scope == s)
                    {
                        if plan.screenshot_bytes() > 0 {
                            m.explain(
                                format!("同时删除截图附件，共 {} 字节。", plan.screenshot_bytes()),
                                Tone::Warn,
                            )
                        }
                        m.explain(
                            format!(
                                "将删除当前资料、{} 条旧版本与派生索引。{} 条引用会失去原文。",
                                plan.revisions(),
                                plan.citations()
                            ),
                            Tone::Warn,
                        );
                        let selected = books.remove_copies.len();
                        if !plan.copies().is_empty() {
                            m.section(format!(
                                "独立副本 · 默认保留，已选 {} / {}",
                                selected,
                                plan.copies().len()
                            ));
                            for item in plan.copies() {
                                if removable_copy(&c.b, item) {
                                    m.toggle(
                                        &format!(
                                            "同时删除 #{} · {} · {}",
                                            item.id,
                                            c.b.project_label(item.scope.workspace),
                                            c.b.identity_label(item.scope.environment)
                                        ),
                                        books.remove_copies.contains(item),
                                        key(A::CopyRemoval(item.id)),
                                    )
                                } else {
                                    m.label(format!("保留 #{} · 当前身份无权操作", item.id))
                                }
                            }
                            m.explain("同时删除的副本会连同历史版本和索引一起清除，其他项目对它的引用将失去原文。",Tone::Warn);
                        }
                        if self
                            .local_record(s, *id)
                            .is_ok_and(|r| r.kind == Kind::Note)
                        {
                            m.explain("各窗口尚未保存的正文改动会作为临时草稿保留，可在「笔记」中另存或放弃。",Tone::Subtle)
                        }
                        m.key("取消", Intent::Back);
                        if selected == 0 {
                            m.danger("确认删除原件", key(A::Delete));
                        } else {
                            m.danger(&format!("确认删除原件与 {selected} 份副本"), key(A::Delete));
                        }
                    } else if books
                        .requested
                        .values()
                        .any(|(scope, what)| *scope == s && *what == l.what)
                    {
                        m.label("正在核对引用和副本…")
                    } else {
                        m.status("原资料已改变，请重新核对", Tone::Warn)
                    }
                }
                View::Edit(id) => {
                    let Some(row) = books
                        .editing
                        .as_ref()
                        .filter(|r| r.scope == s && r.id == *id)
                    else {
                        m.status("原资料已移除或已改变", Tone::Warn);
                        let field = Field::Detached(s, *id);
                        if self.edits.contains_key(&field) {
                            m.key(
                                "继续编辑文字草稿",
                                Intent::Show(Sheet::Notes(crate::notebook::View::Edit(field))),
                            )
                        }
                        return;
                    };
                    m.input(Field::Title);
                    m.input(Field::Folder);
                    if row.kind == Kind::Bookmark {
                        m.input(Field::Url)
                    } else {
                        m.input(Field::NoteEdit(s, *id))
                    }
                    m.action("保存新版本", key(A::Update(*id)))
                }
                View::Prior => {
                    m.input(Field::Query);
                    m.action("搜索历史版本", key(A::History));
                    for row in books.historical.iter().filter(|r| r.scope == s) {
                        m.button(
                            "◴",
                            &row.title,
                            format!("v{}", row.version),
                            key(A::Compare(row.id, row.version)),
                        )
                    }
                }
                View::Recent(id) => {
                    let Some(cmp) = books
                        .comparison
                        .as_ref()
                        .filter(|d| d.old.scope == s && d.old.id == *id)
                    else {
                        m.label("正在比较…");
                        return;
                    };
                    let delta = &cmp.delta;
                    m.status(
                        format!(
                            "v{} → v{} · 新增 {} 段 · 移除 {} 段 · 移动 {} 段",
                            delta.from,
                            delta.to,
                            delta.added.len(),
                            delta.removed.len(),
                            delta.moved.len()
                        ),
                        Tone::Accent,
                    );
                    if cmp.old.kind == Kind::Note {
                        m.key("另存旧版副本", key(A::UseVersion))
                    }
                    if cmp.old.version > 1 {
                        m.button(
                            "◴",
                            "更早版本",
                            format!("v{}", delta.from - 1),
                            key(A::Compare(*id, delta.from - 1)),
                        )
                    }
                    m.section("新增");
                    for p in &delta.added {
                        m.explain(&p.text, Tone::Good)
                    }
                    m.section("原有");
                    for p in &delta.removed {
                        m.explain(&p.text, Tone::Warn)
                    }
                    m.section(format!("v{} · {}", delta.from, cmp.old.title));
                    m.paragraph(&cmp.old.body);
                    m.section(format!("v{} · {}", delta.to, cmp.current.title));
                    m.paragraph(&cmp.current.body);
                }
                View::Export => {
                    m.explain("导出此工作区与身份下的书签、历史、笔记和资料正文。JSON 文件未经加密，请保存在可信位置。",Tone::Warn);
                    m.input(Field::Path);
                    m.action("导出到新文件", key(A::Export))
                }
            },
            _ => {}
        }
    }
    pub fn remember_reading(&mut self, l: &Layer) {
        if l.what != Sheet::Tool(Tool::Read) || l.mode != 0 {
            return;
        }
        if let Some(cap) = self.books.capture.as_ref().filter(|c| {
            c.tab == l.target.tab && c.document == l.target.document && c.scope == scope(l.target)
        }) {
            if self.books.marks.len() >= 80 {
                self.books.marks.clear()
            }
            self.books.marks.insert(
                l.target,
                (l.scroll, l.board.page_positions(), read_key(&cap.text)),
            );
        }
    }
    pub fn resume_reading(&mut self, target: Target, hash: u64) {
        if let Some((at, pages, old)) = self.books.marks.get(&target)
            && let Some(l) = self
                .stack
                .iter_mut()
                .chain(self.dock.iter_mut().map(|v| &mut v.1))
                .find(|l| l.target == target && l.what == Sheet::Tool(Tool::Read) && l.mode == 0)
        {
            if *old == hash {
                l.scroll = *at;
                l.board.set_page_positions(pages.clone())
            } else {
                l.scroll = 0.;
                l.board = Default::default();
                self.say("正文已改变，已从开头展示新内容")
            }
        }
    }
    pub fn reading_panel(&self, c: &Core, l: &Layer, m: &mut Panel) {
        use ReaderChange::*;
        let p = &c.b.prefs;
        let Some(cap) = self.books.capture.as_ref().filter(|c| {
            c.tab == l.target.tab && c.document == l.target.document && c.scope == scope(l.target)
        }) else {
            if c.b.resolve(l.target).is_err() {
                m.explain(
                    "出发页已经切换，未读取后来的网页。请回到要阅读的页面重新打开阅读视图。",
                    Tone::Warn,
                )
            } else {
                m.explain(
                    "正文尚未就绪。页面没有可读文字或提取失败时，可重新读取或返回原页。",
                    Tone::Subtle,
                );
                m.key("重新读取", key(A::Capture))
            }
            m.key("返回原页", Intent::Dismiss);
            return;
        };
        if l.mode == 0 {
            let single = if l.cap > 0. { l.scroll / l.cap } else { 1. };
            let progress = l.board.progress(single);
            m.badge = format!("{:.0}%", progress * 100.);
            m.progress(progress, Tone::Accent)
        }
        m.section(&cap.title);
        if !cap.author.is_empty() {
            m.label(format!("页面署名  ·  {}", cap.author))
        }
        m.button(
            "↗",
            navigation::host(&cap.url),
            "复制原地址",
            Intent::Copy(cap.url.clone()),
        );
        if c.b.resolve(l.target).is_err() {
            m.status("原页面已变化，当前仍为先前正文", Tone::Warn)
        }
        let button = |a| key(A::Font(a));
        m.keys([
            ("正文", key(A::ReadMode(0)), l.mode == 0),
            ("链接", key(A::ReadMode(1)), l.mode == 1),
            ("表格", key(A::ReadMode(2)), l.mode == 2),
            ("排版", key(A::ReadMode(3)), l.mode == 3),
        ]);
        if l.mode == 3 {
            m.section("正文排版");
            m.label(format!(
                "字号 {}   ·   行距 {}%   ·   最宽 {} DIP",
                p.reader_size, p.line_height, p.reader_width
            ));
            m.keys([
                ("字 −", button(Size(-1)), false),
                ("字 +", button(Size(1)), false),
                ("紧凑", button(Lines(-5)), false),
                ("疏朗", button(Lines(5)), false),
            ]);
            m.keys([
                ("窄一些", button(Column(-40)), false),
                ("宽一些", button(Column(40)), false),
            ]);
            m.chips(
                crate::prefs::FONTS
                    .iter()
                    .enumerate()
                    .map(|(n, name)| (name.to_string(), button(Face(n)), n == p.reader_font))
                    .collect(),
                2,
            );
            m.keys([
                ("随主题", button(Tint(0)), p.reader_tint == 0),
                ("纸本", button(Tint(1)), p.reader_tint == 1),
                ("青瓷", button(Tint(2)), p.reader_tint == 2),
                ("暗夜", button(Tint(3)), p.reader_tint == 3),
            ]);
            if p.contrast {
                m.status("高对比开启，配色跟随主题", Tone::Accent)
            }
            m.reader(cap.text.graphemes(true).take(100).collect::<String>());
            m.action("返回阅读位置", key(A::ReadMode(0)));
            m.key("从头开始", button(Start));
            return;
        }
        if !c.b.scope_private(scope(l.target)) {
            m.keys([
                ("存入资料库", key(A::SaveCapture), false),
                ("复制 Markdown", Intent::Copy(cap.markdown()), false),
                ("刷新", key(A::Capture), false),
            ])
        } else {
            m.label("无痕阅读，正文不写入普通资料库")
        }
        if cap.truncated {
            m.status("页面较长，已截取可用部分", Tone::Warn)
        }
        match l.mode {
            1 => {
                if cap.links.is_empty() {
                    m.label("未发现可打开的链接")
                }
                for (i, link) in cap.links.iter().enumerate() {
                    m.button(
                        "↗",
                        &link.title,
                        navigation::host(&link.url),
                        key(A::Link(i)),
                    )
                }
            }
            2 => {
                if cap.tables.is_empty() {
                    m.label("未发现可提取的表格")
                }
                for (i, table) in cap.tables.iter().enumerate() {
                    m.button(
                        "▤",
                        format!("表格 {} · {} 行", i + 1, table.len()),
                        "复制 CSV",
                        key(A::Csv(i)),
                    );
                    m.table(table)
                }
            }
            _ => {
                if !cap.selection.is_empty() {
                    m.explain(&cap.selection, Tone::Accent)
                }
                if cap.text.trim().is_empty() {
                    m.explain(
                        "没有提取到可阅读的正文，原页面和阅读位置已保留。",
                        Tone::Warn,
                    )
                } else {
                    m.reader(&cap.text)
                }
            }
        }
        m.key("返回原页", Intent::Dismiss)
    }
}
pub fn read_key(text: &str) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

#[cfg(test)]
mod line_binding_tests {
    use super::LineBindings;
    #[test]
    fn single_conclusion_is_not_its_bibliography() {
        let selected = [(8, 1), (11, 3)];
        assert_eq!(
            LineBindings::resolve("  单条结论  ", &selected, None).unwrap(),
            [0, 0]
        );
        assert!(LineBindings::resolve("  ", &selected, None).is_err());
        assert!(LineBindings::resolve("结论", &[], None).is_err());
    }

    #[test]
    fn multiline_requires_matching_text_source_version_and_nonblank_line() {
        let text = "第一条\n\n第三条";
        let selected = [(8, 1), (11, 3)];
        let mut binding = LineBindings::new(text);
        binding.links.insert(selected[0], 2);
        assert!(LineBindings::resolve(text, &selected, Some(&binding)).is_err());
        binding.links.insert(selected[1], 1);
        assert!(LineBindings::resolve(text, &selected, Some(&binding)).is_err());
        binding.links.insert(selected[1], 0);
        assert_eq!(
            LineBindings::resolve(text, &selected, Some(&binding)).unwrap(),
            [2, 0]
        );
        assert!(LineBindings::resolve(text, &[(8, 2)], Some(&binding)).is_err());
        assert!(LineBindings::resolve("更新\n\n第三条", &selected, Some(&binding)).is_err());
    }
}
