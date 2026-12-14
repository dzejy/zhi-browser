use super::{Error, Kind, Record, Result, Scope, Store, passage_bounds, version_at};
use crate::store::{lookup, write_record};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reference {
    pub source: u64,
    pub version: u64,
    /// Zero-based line in the note, counting empty lines.
    pub line: usize,
    pub quote: String,
    pub occurrence: usize,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub enum CitationState {
    #[default]
    Current,
    Moved,
    Changed,
    Ambiguous,
    Missing,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Citation {
    pub id: u64,
    pub note: u64,
    pub source: Option<u64>,
    pub version: u64,
    pub line: usize,
    pub start: usize,
    pub end: usize,
    pub quote: String,
    pub state: CitationState,
    pub title: String,
    pub url: String,
    pub old_line: usize,
    pub new_line: Option<usize>,
    pub new_start: Option<usize>,
    pub conclusion_changed: bool,
    pub conclusion: String,
}

fn insert(db: &Connection, note: &Record, input: &Reference) -> Result<u64> {
    if note.kind != Kind::Note
        || note.id == input.source
        || note
            .body
            .lines()
            .nth(input.line)
            .is_none_or(|s| s.trim().is_empty())
    {
        return Err(Error::Invalid("笔记行号或来源"));
    }
    let src = version_at(db, note.scope, input.source, input.version)?.ok_or(Error::Conflict)?;
    if !matches!(src.kind, Kind::Excerpt | Kind::Source | Kind::Note) {
        return Err(Error::Denied);
    }
    let (start, end) = passage_bounds(&src.body, &input.quote, input.occurrence)?;
    let args = params![
        note.id,
        src.id,
        src.version,
        start,
        end,
        input.line,
        note.version
    ];
    let existing=db.query_row("SELECT id FROM citations WHERE note=? AND source=? AND version=? AND start=? AND end=? AND note_line=? AND note_version=?",
        args,|r|r.get::<_,u64>(0)).optional()?;
    if let Some(id) = existing {
        return Ok(id);
    }
    if db.query_row(
        "SELECT count(*) FROM citations WHERE note=?",
        [note.id],
        |r| r.get::<_, usize>(0),
    )? >= 512
    {
        return Err(Error::Invalid("单份笔记引用过多"));
    }
    db.execute("INSERT INTO citations(note,source,version,start,end,note_line,note_version) VALUES(?,?,?,?,?,?,?)",args)?;
    Ok(db.last_insert_rowid() as u64)
}

fn line_index(s: &str, offset: usize) -> usize {
    s[..offset].bytes().filter(|b| *b == b'\n').count()
}

fn locate(old: &Record, now: &Record, cite: &mut Citation) -> Result<()> {
    let quote = old
        .body
        .get(cite.start..cite.end)
        .filter(|v| !v.is_empty())
        .ok_or(Error::Damaged)?;
    cite.quote = quote.into();
    cite.old_line = line_index(&old.body, cite.start);
    cite.title = old.title.clone();
    cite.url = old.url.clone();
    let pos = if old.body == now.body {
        Some(cite.start)
    } else {
        let mut matches = now.body.match_indices(quote);
        let first = matches.next();
        if first.is_none() {
            cite.state = CitationState::Changed;
            None
        } else if matches.next().is_some() || old.body.match_indices(quote).nth(1).is_some() {
            // A duplicate must not silently jump to the wrong occurrence.
            cite.state = CitationState::Ambiguous;
            None
        } else {
            first.map(|(pos, _)| pos)
        }
    };
    if let Some(pos) = pos {
        cite.new_line = Some(line_index(&now.body, pos));
        cite.new_start = Some(pos);
        cite.state = if pos == cite.start && cite.new_line == Some(cite.old_line) {
            CitationState::Current
        } else {
            CitationState::Moved
        };
    }
    Ok(())
}

pub(super) fn read(db: &Connection, note: &Record) -> Result<Vec<Citation>> {
    let mut q=db.prepare_cached("SELECT id,source,version,start,end,note_line,note_version FROM citations WHERE note=? ORDER BY note_line,id")?;
    let mut rows = q.query([note.id])?;
    let mut out = Vec::new();
    let mut size = 0;
    while let Some(row) = rows.next()? {
        let mut c = Citation {
            id: row.get(0)?,
            note: note.id,
            source: row.get(1)?,
            version: row.get(2)?,
            start: row.get(3)?,
            end: row.get(4)?,
            line: row.get(5)?,
            ..Default::default()
        };
        let nv = row.get(6)?;
        let old_note = version_at(db, note.scope, note.id, nv)?.ok_or(Error::Damaged)?;
        c.conclusion = old_note
            .body
            .lines()
            .nth(c.line)
            .ok_or(Error::Damaged)?
            .to_owned();
        if note.body.lines().nth(c.line) != Some(c.conclusion.as_str()) {
            let mut moved = note
                .body
                .lines()
                .enumerate()
                .filter(|(_, v)| *v == c.conclusion);
            let index = moved.next().map(|(i, _)| i);
            if let Some(i) = index
                && moved.next().is_none()
            {
                c.line = i
            } else {
                c.conclusion_changed = true
            }
        }
        if let Some(id) = c.source
            && let Some(current) = lookup(db, note.scope, id)?
            && let Some(old) = version_at(db, note.scope, id, c.version)?
        {
            locate(&old, &current, &mut c)?;
        } else {
            c.source = None;
            c.state = CitationState::Missing;
            c.start = 0;
            c.end = 0;
            c.version = 0;
        }
        size += c.quote.len() + c.conclusion.len() + c.title.len() + c.url.len();
        if size > 16 * 1024 * 1024 {
            return Err(Error::Invalid("引用内容过大，请分拆笔记"));
        }
        out.push(c);
    }
    Ok(out)
}

impl Store {
    pub fn cite(
        &mut self,
        scope: Scope,
        note_id: u64,
        note_version: u64,
        input: &Reference,
    ) -> Result<u64> {
        let t = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let note = lookup(&t, scope, note_id)?
            .filter(|r| r.version == note_version)
            .ok_or(Error::Conflict)?;
        let id = insert(&t, &note, input)?;
        t.commit()?;
        Ok(id)
    }

    /// All-or-nothing local comparison note. No model is invoked.
    pub fn compose_note(
        &mut self,
        scope: Scope,
        title: &str,
        body: &str,
        references: &[Reference],
    ) -> Result<Record> {
        if references.is_empty() || references.len() > 512 {
            return Err(Error::Invalid("请选择 1 至 512 个来源"));
        }
        let t = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let note = write_record(
            &t,
            &Record {
                scope,
                title: title.into(),
                body: body.into(),
                ..Record::default()
            },
            None,
        )?;
        for input in references {
            insert(&t, &note, input)?;
        }
        t.commit()?;
        Ok(note)
    }

    pub fn citations(&self, scope: Scope, note_id: u64) -> Result<Vec<Citation>> {
        let t = self.db.unchecked_transaction()?;
        let note = lookup(&t, scope, note_id)?
            .filter(|r| r.kind == Kind::Note)
            .ok_or(Error::Conflict)?;
        let out = read(&t, &note)?;
        t.commit()?;
        Ok(out)
    }
}
