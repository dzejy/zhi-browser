//! A changed quote is not evidence that a nearby line means the same thing.
//! The user must choose the candidate. Only those three fragments enter an
//! otherwise empty draft. Both source records have separate local stamps.
use super::*;
use crate::library::{BookAction as B, View};
use zhi_data::{Citation, CitationState, Passage, Store};

const STALE: &str = "笔记、出处或授权已变化。请回到笔记重新核对";
const BUSY: &str = "研究草稿已有内容，请先处理原稿或新建一轮再复查";
const ASK: &str = "只复查这条原结论。对照旧引文与选中的新版段落，逐字引用两处依据并标注 [2]。说明原结论应保留、更正还是证据不足。两段是否对应尚未核实，不能确定时请明确指出。";

#[derive(Clone, Copy, PartialEq, Eq)]
struct Request {
    ticket: Id,
    target: Target,
    note: Id,
    version: Id,
    cite: Id,
}
impl Request {
    fn sheet(self) -> Sheet {
        Sheet::Study(View::Recheck(self.note, self.version, self.cite))
    }
    fn live(self, c: &Core, l: &Layer) -> bool {
        let s = scope(self.target);
        self.target == l.target
            && self.sheet() == l.what
            && c.life.interactive()
            && !c.b.scope_private(s)
            && c.b.resolve(self.target).is_ok_and(|t| {
                !t.act.restricted
                    && t.transient.is_none()
                    && !t.act.controlled
                    && !c.control.active(t.id)
                    && t.scope() == s
            })
            && c.lab.paused_at < self.ticket
            && c.lab
                .source_barrier
                .get(&s)
                .is_none_or(|&v| v < self.ticket)
            && c.lab
                .restricted_at
                .get(&self.target.tab)
                .is_none_or(|&v| v < self.ticket)
            && c.lab
                .workspace_barrier
                .get(&s.workspace)
                .is_none_or(|&v| v < self.ticket)
            && c.lab
                .cancelled_barrier
                .get(&s)
                .is_none_or(|&v| v < self.ticket)
    }
}
fn usable(row: &Record, s: Scope, db: &Store) -> bool {
    row.scope == s
        && !row.excluded
        && !row.private
        && row.id != 0
        && row.version != 0
        && !row.body.trim().is_empty()
        && matches!(
            row.kind,
            RecordKind::Note | RecordKind::Excerpt | RecordKind::Source
        )
        && db.site_excluded(s, &row.url).is_ok_and(|b| !b)
}

pub struct Review {
    request: Request,
    note: Stamp,
    source: Stamp,
    quote: Citation,
    passages: Vec<Passage>,
    pos: usize,
}
impl Review {
    pub(crate) fn read(
        db: &Store,
        ticket: Id,
        target: Target,
        note: Id,
        version: Id,
        cite: Id,
    ) -> Fallible<Box<Self>> {
        Self::load(
            db,
            Request {
                ticket,
                target,
                note,
                version,
                cite,
            },
        )
    }
    fn load(db: &Store, request: Request) -> Fallible<Box<Self>> {
        let s = scope(request.target);
        let note = db
            .get(s, request.note)
            .map_err(err)?
            .filter(|r| {
                r.kind == RecordKind::Note && r.version == request.version && usable(r, s, db)
            })
            .ok_or(STALE)?;
        let quote = db
            .citations(s, note.id)
            .map_err(err)?
            .into_iter()
            .find(|v| {
                v.id == request.cite
                    && v.note == note.id
                    && !crate::library::bibliography(v)
                    && v.state == CitationState::Changed
                    && !v.conclusion_changed
                    && note.body.lines().nth(v.line) == Some(v.conclusion.as_str())
            })
            .ok_or(STALE)?;
        let source = quote.source.filter(|i| *i != note.id).ok_or(STALE)?;
        let before = db
            .version(s, source, quote.version)
            .map_err(err)?
            .filter(|r| {
                usable(r, s, db) && r.body.get(quote.start..quote.end) == Some(quote.quote.as_str())
            })
            .ok_or(STALE)?;
        let after = db
            .get(s, source)
            .map_err(err)?
            .filter(|r| usable(r, s, db) && r.version > before.version && r.kind == before.kind)
            .ok_or(STALE)?;
        let source = memory::attached(&after);
        if memory::attached(&before).local_origin != source.local_origin {
            return Err("原站点已变化，请先在本机核对两版来源".into());
        }
        let passages = after.passages();
        let pos = passages
            .iter()
            .enumerate()
            .min_by_key(|(_, v)| v.line.abs_diff(quote.old_line))
            .map(|(p, _)| p)
            .ok_or("新版没有可核对的段落")?;
        Ok(Box::new(Self {
            request,
            note: memory::attached(&note),
            source,
            quote,
            passages,
            pos,
        }))
    }
    pub(crate) fn affected(&self, s: Scope, id: Id) -> bool {
        scope(self.request.target) == s && [self.note.id, self.source.id].contains(&id)
    }
    pub(crate) fn live(&self, c: &Core, l: &Layer) -> bool {
        self.request.live(c, l)
    }
    pub(crate) fn choose(&mut self, c: &Core, l: &Layer, ticket: Id, pos: usize) -> Fallible {
        if !self.live(c, l) || ticket != self.request.ticket || pos >= self.passages.len() {
            return Err(STALE.into());
        }
        self.pos = pos;
        Ok(())
    }
    pub(crate) fn select(
        &self,
        c: &Core,
        l: &Layer,
        ticket: Id,
        pos: usize,
    ) -> Fallible<Selection> {
        if !self.live(c, l) || ticket != self.request.ticket || pos != self.pos {
            return Err(STALE.into());
        }
        self.selection(pos)
    }
    fn selection(&self, pos: usize) -> Fallible<Selection> {
        let p = self.passages.get(pos).ok_or(STALE)?;
        let q = &self.quote;
        if [&q.conclusion, &q.quote, &p.text]
            .iter()
            .any(|v| v.trim().is_empty() || v.chars().count() > 4_000)
        {
            return Err("单段超过 4,000 字或为空，请手动摘录较短的原文".into());
        }
        Ok(Selection {
            request: self.request,
            note: self.note.clone(),
            source: self.source.clone(),
            pos,
            conclusion: format!("原结论 · 第 {} 行\n{}", q.line + 1, q.conclusion),
            comparison: format!(
                "旧引文 · 版本 {} 第 {} 行\n{}\n\n用户选中的新版段落 · 版本 {} 第 {} 行\n{}",
                q.version,
                q.old_line + 1,
                q.quote,
                self.source.version,
                p.line + 1,
                p.text
            ),
        })
    }
    pub(crate) fn panel(&self, m: &mut Panel) {
        let ticket = self.request.ticket;
        let q = &self.quote;
        let p = &self.passages[self.pos];
        let last = self.passages.len() - 1;
        m.explain(
            "新版已找不到原句。先按旧行号寻找相近位置，请核对是否对应。",
            Tone::Warn,
        );
        m.section(format!("原结论 · 第 {} 行", q.line + 1));
        m.paragraph(&q.conclusion);
        m.section(format!(
            "旧引文 · 版本 {} 第 {} 行",
            q.version,
            q.old_line + 1
        ));
        m.paragraph(&q.quote);
        m.section(format!(
            "新版候选 · 版本 {} 第 {} 行",
            self.source.version,
            p.line + 1
        ));
        if last > 0 {
            let line = |pos| Intent::Book(B::CheckLine(ticket, pos));
            if last > 10 {
                m.keys([
                    ("前十段", line(self.pos.saturating_sub(10)), false),
                    ("后十段", line((self.pos + 10).min(last)), false),
                ]);
            }
            m.keys([
                ("上一段", line(self.pos.saturating_sub(1)), false),
                ("下一段", line((self.pos + 1).min(last)), false),
            ]);
        }
        m.paragraph(&p.text);
        match self.selection(self.pos) {
            Ok(_) => {
                m.explain("只将这三段加入空白研究草稿。原笔记和引文不会改动。发送前仍需核对材料与接收方。",Tone::Subtle);
                m.action(
                    "选中这段，加入研究草稿",
                    Intent::Book(B::Reask(ticket, self.pos)),
                );
            }
            Err(e) => m.explain(e, Tone::Warn),
        }
        m.key("暂不处理", Intent::Back)
    }
}

#[derive(PartialEq, Eq)]
pub struct Selection {
    request: Request,
    note: Stamp,
    source: Stamp,
    pos: usize,
    conclusion: String,
    comparison: String,
}
impl Selection {
    pub(crate) fn revalidate(self, db: &Store) -> Fallible<Box<Self>> {
        let fresh = Review::load(db, self.request)?.selection(self.pos)?;
        if self != fresh {
            return Err(STALE.into());
        }
        Ok(Box::new(fresh))
    }
    pub(crate) fn matches(&self, c: &Core, l: &Layer, review: &Review) -> bool {
        self.request.live(c, l)
            && review.request == self.request
            && review.pos == self.pos
            && review.selection(self.pos).is_ok_and(|v| v == *self)
    }
    fn paper(&self, stamp: &Stamp, title: &str, text: &str) -> Paper {
        Paper {
            item: Material::text(
                stamp.id,
                Target {
                    tab: 0,
                    document: stamp.version,
                    ..self.request.target
                },
                title,
                "",
                text,
            )
            .version(stamp.version)
            .kind(Kind::Selection),
            stamp: Some(stamp.clone()),
            thumbnail: None,
        }
    }
}
impl Shell {
    pub(crate) fn lab_reask(
        &mut self,
        c: &mut Core,
        item: &Selection,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let target = item.request.target;
        let k = Key {
            window: self.id,
            target,
        };
        if self.context_tab(&c.b).map(|t| t.target()) != Some(target)
            || !self.permits_target(c, target)
            || !self
                .visible_layer()
                .is_some_and(|l| item.request.live(c, l))
        {
            return Err(STALE.into());
        }
        let blank = |c: &Core| {
            !c.lab.acquiring(k)
                && c.lab.drafts.get(&k).is_none_or(|d| {
                    d.pending == 0
                        && d.papers.is_empty()
                        && d.questions.is_empty()
                        && d.text.trim().is_empty()
                        && d.action.is_none()
                        && d.recipients_locked.is_empty()
                })
        };
        if !blank(c)
            || self.lab_ui.key == Some(k) && !self.text(Field::Question, cx).trim().is_empty()
        {
            return Err(BUSY.into());
        }
        self.lab_quick(c, target, None, w, cx)?;
        if !blank(c) || !self.text(Field::Question, cx).trim().is_empty() {
            return Err(BUSY.into());
        }
        self.lab_reset(Section::Home);
        c.lab_attach(
            k,
            item.paper(&item.note, "待复查的原结论", &item.conclusion),
        )?;
        if let Err(e) = c
            .lab_attach(
                k,
                item.paper(&item.source, "原句和选定段落", &item.comparison),
            )
            .and_then(|_| self.lab_write_question(c, k, ASK, w, cx))
        {
            c.lab.draft(k).papers.clear();
            return Err(e);
        }
        c.lab
            .msg(k, "仅加入原结论、旧引文与选中段落。尚未发送", Tone::Good);
        Ok(())
    }
}
