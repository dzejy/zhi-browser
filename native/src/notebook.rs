//! Volatile edits have a source but no authority over that source. A draft
//! becomes searchable only when the user chooses to save it. A closed or
//! reloaded page cannot acquire the text of its predecessor.
use crate::{
    model::*,
    panel::{Panel, Tone},
    runtime::{Core, record},
    shell::{Cx, Shell},
    spaces::WindowForm,
    storage::{Response, Update},
    ui::*,
};
use gpui::{self as g, Window};
use std::collections::{HashMap, HashSet};
use zhi_data::{Kind, Record, Scope};
use zhi_intelligence::Target;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    Choose,
    Edit(Field),
    Exit(Id),
    Forget(Field),
    Discard(Id),
}
impl View {
    pub fn name(self) -> &'static str {
        match self {
            Self::Exit(_) => "退出前保存笔记",
            Self::Discard(_) | Self::Forget(_) => "确认放弃临时内容",
            Self::Choose => "未保存的笔记",
            Self::Edit(_) => "继续编辑草稿",
        }
    }
    pub fn modal(self) -> bool {
        matches!(self, Self::Exit(_) | Self::Forget(_) | Self::Discard(_))
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Op {
    Save(Field),
    All(Id),
    Leave(Id),
    Clear(Field),
}
fn item(v: View) -> Intent {
    Intent::Show(Sheet::Notes(v))
}
#[derive(Clone)]
struct Source {
    row: Record,
    version: u64,
}
struct Write {
    ticket: Id,
    fields: Vec<(Field, String)>,
    close: Option<Id>,
}
#[derive(Default)]
pub struct Notebook {
    sources: HashMap<Field, Source>,
    pending: Option<Write>,
    error: String,
    plan: Option<(Id, Intent)>,
    watched: HashSet<Id>,
    pub dirty: bool,
}
fn scope(t: Target) -> Scope {
    Scope {
        workspace: t.workspace,
        environment: t.environment,
    }
}
fn where_from(f: Field) -> Option<Scope> {
    match f {
        Field::Memo(t) => Some(scope(t)),
        Field::CompareMemo(workspace, environment) => Some(Scope {
            workspace,
            environment,
        }),
        Field::NoteEdit(s, _) | Field::Detached(s, _) => Some(s),
        _ => None,
    }
}
impl Notebook {
    pub fn open(&mut self, c: &Core, t: Target) -> Fallible {
        let tab = c.b.resolve(t)?;
        if c.b.private(t.tab) {
            return Err("临时身份无法保存笔记".into());
        }
        let mut row = record(tab, Kind::Note);
        if !tab.durable() {
            row.url.clear();
            row.title = "本机笔记".into()
        }
        self.sources
            .entry(Field::Memo(t))
            .or_insert(Source { row, version: 0 });
        self.dirty = true;
        Ok(())
    }
    pub fn original(&mut self, source: &Record) {
        let field = Field::NoteEdit(source.scope, source.id);
        self.sources.entry(field).or_insert_with(|| Source {
            row: source.clone(),
            version: source.version,
        });
        self.dirty = true
    }
    pub fn clean(&self, f: Field, text: &str) -> bool {
        self.sources
            .get(&f)
            .is_some_and(|v| v.version > 0 && text == v.row.body)
    }
    pub fn version(&self, s: Scope, id: Id) -> Option<u64> {
        self.sources.get(&Field::NoteEdit(s, id)).map(|v| v.version)
    }
    pub fn forget(&mut self, f: Field) {
        self.sources.remove(&f);
        self.dirty = true
    }
    pub fn committed(&mut self, record: &Record) {
        let f = Field::NoteEdit(record.scope, record.id);
        if let Some(v) = self.sources.get_mut(&f) {
            v.version = record.version;
            v.row = record.clone()
        }
        self.dirty = true
    }
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }
    pub fn writing(&self, id: Id) -> bool {
        self.pending.as_ref().is_some_and(|v| v.ticket == id)
    }
}
impl Shell {
    pub fn detach_note(&mut self, s: Scope, id: Id, w: &mut Window, cx: &mut Cx) {
        let old = Field::NoteEdit(s, id);
        let Some(editor) = self.edits.remove(&old) else {
            return;
        };
        let text = editor.read(cx).value().to_owned();
        let dirty = !self.notebook.clean(old, &text) && !text.trim().is_empty();
        self.notebook.forget(old);
        if self.pending_focus == Some(old) {
            self.pending_focus = None
        }
        if !dirty {
            return;
        }
        // A fresh editor has no undo snapshots or attachment, title, URL,
        // version, tab or citation authority from the removed original.
        let draft = Field::Detached(s, id);
        self.notebook.sources.insert(
            draft,
            Source {
                row: Record {
                    title: "原件已删除 · 文字草稿".into(),
                    scope: s,
                    kind: Kind::Note,
                    ..Default::default()
                },
                version: 0,
            },
        );
        self.set(draft, text, w, cx);
        if let Some(l) = self.stack.last_mut()
            && scope(l.target) == s
            && matches!(l.what,Sheet::Study(crate::library::View::Edit(n)) if n==id)
        {
            l.what = Sheet::Notes(View::Edit(draft));
            self.pending_focus = Some(draft);
        }
        self.say("原件已删除，未保存的正文保留在本窗口草稿中");
    }
    fn memo_draft_fields(&self, s: Option<Scope>, cx: &g::App) -> Vec<Field> {
        let mut fields = self
            .edits
            .iter()
            .filter_map(|(f, e)| {
                let original = where_from(*f)?;
                if s.is_some_and(|wanted| wanted != original) {
                    return None;
                }
                let text = e.read(cx).value();
                if let Some(src) = self.notebook.sources.get(f)
                    && src.version > 0
                {
                    return (text != src.row.body).then_some(*f);
                }
                (!text.trim().is_empty()).then_some(*f)
            })
            .collect::<Vec<_>>();
        fields.sort_by_key(|f| match *f {
            Field::Memo(t) => (t.workspace, t.environment, 0, t.tab, t.document),
            Field::CompareMemo(ws, e) => (ws, e, 1, 0, 0),
            Field::NoteEdit(s, n) => (s.workspace, s.environment, 2, n, 0),
            Field::Detached(s, n) => (s.workspace, s.environment, 3, n, 0),
            _ => unreachable!(),
        });
        fields
    }
    pub fn memo_idle(&mut self, cx: &Cx) {
        if !self.notebook.dirty {
            return;
        }
        self.notebook.dirty = false;
        let mut watched = self
            .memo_draft_fields(None, cx)
            .into_iter()
            .filter_map(|f| {
                if let Field::Memo(t) = f {
                    Some(t.tab)
                } else {
                    None
                }
            })
            .collect::<HashSet<_>>();
        watched.extend(self.portal.pending_notes(cx));
        if watched == self.notebook.watched {
            return;
        }
        let mut c = self.shared.borrow_mut();
        for &id in self.notebook.watched.difference(&watched) {
            if let Some(t) = c.b.tab_mut(id) {
                t.act.memo_owners.remove(&self.id);
            }
        }
        for &id in watched.difference(&self.notebook.watched) {
            if let Some(t) = c.b.tab_mut(id) {
                t.act.memo_owners.insert(self.id);
            }
        }
        self.notebook.watched = watched;
        c.repaint()
    }
    pub fn draft_summary(&self, s: Scope, m: &mut Panel, cx: &Cx) {
        let count = self.memo_draft_fields(Some(s), cx).len();
        if count > 0 {
            m.button(
                "✎",
                format!("继续编辑 {count} 份草稿"),
                "本次运行",
                item(View::Choose),
            )
        }
    }
    pub fn has_notes(&self, workspace: Id, cx: &Cx) -> bool {
        self.memo_draft_fields(None, cx)
            .iter()
            .filter_map(|&f| where_from(f))
            .any(|s| s.workspace == workspace)
            || self.portal.notes_in(workspace, cx)
    }
    pub fn confirm_notes(
        &mut self,
        c: &mut Core,
        next: Intent,
        w: &mut Window,
        cx: &mut Cx,
    ) -> bool {
        if self.portal.active || matches!(self.surfaces.form, WindowForm::Pin | WindowForm::Search)
        {
            return false;
        }
        if self.portal.occupied() {
            self.say("请先合回独立工具，输入和任务均会保留");
            return true;
        }
        if self.notebook.pending.is_some()
            || self.books.managing()
            || !self.books.writing.is_empty()
            || self.studio.writing()
        {
            self.say("正在等待保存回执，请稍候。未关闭窗口");
            cx.notify();
            return true;
        }
        if self.memo_draft_fields(None, cx).is_empty() {
            return false;
        }
        if self
            .stack
            .last()
            .is_some_and(|v| matches!(v.what, Sheet::Notes(View::Exit(_) | View::Discard(_))))
        {
            return true;
        }
        let Some(target) = self
            .context_tab(&c.b)
            .map(Tab::target)
            .or_else(|| self.pop().map(|l| l.target))
            .or_else(|| c.b.current(self.ws).map(Tab::target))
        else {
            self.say("请先恢复工作区以处理笔记草稿");
            return true;
        };
        let ticket = c.ticket();
        self.notebook.plan = Some((ticket, next));
        self.notebook.error.clear();
        let mut l = Layer::new(
            Sheet::Notes(View::Exit(ticket)),
            Intent::Exit,
            self.anchor(&Intent::Exit),
            target,
            self.focused(w, cx),
        );
        l.parent_row = false;
        self.stack.push(l);
        self.for_shell(w, cx);
        self.keyboard = None;
        cx.notify();
        true
    }
    pub fn memo_panel(&self, c: &Core, l: &Layer, m: &mut Panel, view: View, cx: &Cx) {
        let s = scope(l.target);
        let state = &self.notebook;
        if !state.error.is_empty() {
            m.explain(&state.error, Tone::Warn)
        }
        if state.pending.is_some() {
            m.status("正在写入，关闭后仍须等待成功回执", Tone::Accent)
        }
        match view {
            View::Choose => {
                m.label("仅当前身份与工作区可见，尚未加入资料库");
                for field in self.memo_draft_fields(Some(s), cx) {
                    let name = state
                        .sources
                        .get(&field)
                        .map_or("对照笔记", |v| v.row.title.as_str());
                    let chars = self.text(field, cx).chars().count();
                    m.button("✎", name, format!("{chars} 字"), item(View::Edit(field)))
                }
            }
            View::Edit(field) => {
                if where_from(field) != Some(s)
                    || c.b.scope_private(s)
                    || !self.edits.contains_key(&field)
                {
                    m.status("草稿已清理或原身份已离开", Tone::Warn);
                    return;
                }
                if let Some(source) = state.sources.get(&field) {
                    m.label(&source.row.title)
                }
                m.input(field);
                m.explain(
                    "保存一份独立笔记，沿用原工作区和身份。不会修改原有资料。",
                    Tone::Subtle,
                );
                m.action("保存为笔记", Intent::Draft(Op::Save(field)));
                m.danger("放弃这份草稿…", item(View::Forget(field)));
            }
            View::Exit(id) => {
                let fields = self.memo_draft_fields(None, cx);
                m.explain(format!("本窗口有 {} 份尚未保存的笔记。可以分别存为原工作区中的新笔记，既有资料和版本不会改变。",fields.len()),Tone::Warn);
                m.label("离开前一次写入。任意一份失败会保留全部草稿。");
                if state.pending.is_none() {
                    m.action("保存所有草稿后继续", Intent::Draft(Op::All(id)));
                    m.key("返回编辑", Intent::Dismiss);
                    m.danger("放弃所有未保存内容…", item(View::Discard(id)))
                }
            }
            View::Forget(field) => {
                m.explain("清除这一份临时草稿，已保存的资料不受影响。", Tone::Warn);
                m.key("继续编辑", Intent::Dismiss);
                m.danger("确认放弃草稿", Intent::Draft(Op::Clear(field)))
            }
            View::Discard(id) => {
                m.explain("本窗口未保存的笔记和对照文字将无法找回。", Tone::Warn);
                m.key("保留并返回", Intent::Dismiss);
                m.danger("放弃临时内容并继续", Intent::Draft(Op::Leave(id)))
            }
        }
    }
    fn reset_draft(&mut self, f: Field, w: &mut Window, cx: &mut Cx) {
        if matches!(f, Field::Detached(..)) {
            self.edits.remove(&f);
            self.notebook.forget(f);
            return;
        }
        if let Some(src) = self.notebook.sources.get(&f)
            && src.version > 0
        {
            self.set(f, src.row.body.clone(), w, cx)
        } else {
            self.set(f, "", w, cx)
        }
        self.notebook.dirty = true
    }
    fn note_resume(&mut self, c: &mut Core, id: Id, w: &mut Window, cx: &mut Cx) -> Fallible {
        if self.notebook.plan.as_ref().is_none_or(|(n, _)| *n != id) {
            return Err("窗口状态已经改变，暂不退出".into());
        }
        let next = self.notebook.plan.take().unwrap().1;
        self.stack
            .retain(|v| !matches!(v.what, Sheet::Notes(View::Exit(_) | View::Discard(_))));
        if !w.is_window_active() && !cfg!(feature = "qa") {
            self.say("已处理草稿。焦点已移开，保留当前窗口");
            return Ok(());
        }
        self.execute(c, next, self.fallback(), 0, w, cx)
    }
    pub fn memo_action(&mut self, c: &mut Core, op: Op, w: &mut Window, cx: &mut Cx) -> Fallible {
        if self.notebook.pending.is_some()
            || self.books.managing()
            || !self.books.writing.is_empty()
        {
            return Err("正在处理上一项保存".into());
        }
        let l = self.pop().ok_or("草稿面板已收起")?;
        let s = scope(l.target);
        let (fields, close) = match op {
            Op::Save(f) if l.what == Sheet::Notes(View::Edit(f)) && where_from(f) == Some(s) => {
                (vec![f], None)
            }
            Op::Clear(f) if l.what == Sheet::Notes(View::Forget(f)) && where_from(f) == Some(s) => {
                self.reset_draft(f, w, cx);
                self.stack.pop();
                if self
                    .stack
                    .last()
                    .is_some_and(|v| v.what == Sheet::Notes(View::Edit(f)))
                {
                    self.stack.pop();
                }
                self.say("未保存的编辑已放弃");
                return Ok(());
            }
            Op::All(id) if l.what == Sheet::Notes(View::Exit(id)) => {
                (self.memo_draft_fields(None, cx), Some(id))
            }
            Op::Leave(id)
                if l.what == Sheet::Notes(View::Discard(id))
                    && self.notebook.plan.as_ref().is_some_and(|v| v.0 == id) =>
            {
                for f in self.memo_draft_fields(None, cx) {
                    self.reset_draft(f, w, cx)
                }
                return self.note_resume(c, id, w, cx);
            }
            _ => return Err("草稿或窗口已变化，请重新选择".into()),
        };
        let mut records = vec![];
        let mut copied = vec![];
        for f in fields {
            let original = where_from(f).ok_or("草稿来源已关闭")?;
            if c.b.scope_private(original) {
                return Err("有一份草稿的原工作区已关闭。请先恢复该工作区".into());
            }
            let mut row = self
                .notebook
                .sources
                .get(&f)
                .map(|v| v.row.clone())
                .unwrap_or_else(|| Record {
                    title: "对照笔记草稿".into(),
                    scope: original,
                    kind: Kind::Note,
                    ..Default::default()
                });
            if row.scope != original {
                return Err("原身份已改变，不向其他工作区保存".into());
            }
            row.id = 0;
            row.version = 0;
            row.folder = "未完成的笔记".into();
            row.body = self.text(f, cx);
            if row.body.trim().is_empty() {
                return Err("空的编辑不能另存，请输入内容或明确放弃".into());
            }
            if row.title.trim().is_empty() {
                row.title = row.body.chars().take(48).collect()
            }
            if !row.url.is_empty() && !persistable_url(&row.url) {
                row.url.clear()
            }
            copied.push((f, row.body.clone()));
            records.push(row)
        }
        let ticket = c.ticket();
        c.store.run(self.id, ticket, move |db| {
            let saved = db.save_all(&records).map_err(|e| e.to_string())?;
            Ok(Update::NotesSaved(saved.len()))
        })?;
        self.notebook.error.clear();
        self.notebook.pending = Some(Write {
            ticket,
            fields: copied,
            close,
        });
        Ok(())
    }
    pub fn memo_response(
        &mut self,
        c: &mut Core,
        r: Response,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let Some(write) = self.notebook.pending.take() else {
            return Ok(());
        };
        let count = write.fields.len();
        if !matches!(&r.result,Ok(Update::NotesSaved(n))if *n==count) {
            let reason = r.result.err().unwrap_or_else(|| "写入数量不符".to_string());
            self.notebook.error = format!("保存失败，已保留草稿。{reason}");
            return Err(self.notebook.error.clone());
        }
        for (field, text) in write.fields {
            if self.text(field, cx) == text {
                self.reset_draft(field, w, cx)
            }
        }
        self.notebook.error.clear();
        if let Some(ticket) = write.close
            && self
                .pop()
                .is_some_and(|l| l.what == Sheet::Notes(View::Exit(ticket)))
            && self.memo_draft_fields(None, cx).is_empty()
        {
            return self.note_resume(c, ticket, w, cx);
        }
        if self
            .pop()
            .is_some_and(|l| matches!(l.what, Sheet::Notes(View::Edit(_))))
        {
            self.stack.pop();
        }
        self.say(format!("已保存 {count} 份本地笔记"));
        Ok(())
    }
}
