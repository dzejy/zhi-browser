//! Local source versions, anchored passages, comparisons and explicit sharing.
//! All offsets are byte positions into the original UTF-8 string, [start,end).
use crate::model::hash;
use crate::store::lookup;
use crate::{Error, Kind, Record, Result, Scope, Store};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use std::collections::{HashMap, VecDeque};

mod cite;
mod markdown;
mod share;
pub use cite::{Citation, CitationState, Reference};
pub use share::{CopyInfo, DeletionPreview, SharePreview};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Passage {
    pub line: usize,
    pub start: usize,
    pub end: usize,
    pub text: String,
}

impl Record {
    pub fn digest(&self) -> String {
        hash(self.body.as_bytes())
    }
    pub fn passages(&self) -> Vec<Passage> {
        let mut offset = 0;
        self.body
            .split_inclusive('\n')
            .enumerate()
            .filter_map(|(line, part)| {
                let start = offset;
                offset += part.len();
                let text = part.trim_end_matches(['\n', '\r']);
                if text.trim().is_empty() {
                    return None;
                }
                Some(Passage {
                    line,
                    start,
                    end: start + text.len(),
                    text: text.to_owned(),
                })
            })
            .collect()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Delta {
    pub from: u64,
    pub to: u64,
    pub removed: Vec<Passage>,
    pub added: Vec<Passage>,
    pub moved: Vec<(usize, usize)>,
}

impl Delta {
    /// Stable per-passage comparison. Repeated equal lines are paired in
    /// encounter order, so moving one paragraph is distinct from deleting it.
    pub fn between(old: &Record, new: &Record) -> Self {
        let mut output = Self {
            from: old.version,
            to: new.version,
            ..Default::default()
        };
        let old = old.passages();
        let mut positions: HashMap<&str, VecDeque<usize>> = HashMap::new();
        for (i, line) in old.iter().enumerate() {
            positions.entry(&line.text).or_default().push_back(i);
        }
        let mut used = vec![false; old.len()];
        for line in new.passages() {
            if let Some(i) = positions
                .get_mut(line.text.as_str())
                .and_then(VecDeque::pop_front)
            {
                used[i] = true;
                if old[i].line != line.line {
                    output.moved.push((old[i].line, line.line))
                }
            } else {
                output.added.push(line)
            }
        }
        output.removed = old
            .into_iter()
            .zip(used)
            .filter_map(|(line, matched)| (!matched).then_some(line))
            .collect();
        output
    }
}

fn version_at(db: &Connection, scope: Scope, id: u64, version: u64) -> Result<Option<Record>> {
    let Some(current) = lookup(db, scope, id)? else {
        return Ok(None);
    };
    if version == current.version {
        return Ok(Some(current));
    }
    if version == 0 || version > current.version {
        return Ok(None);
    }
    let Some(json) = db
        .query_row(
            "SELECT v.payload FROM revisions AS v JOIN records AS r ON r.id=v.id
        WHERE v.id=? AND v.version=? AND r.workspace=? AND r.environment=? AND r.purging=0",
            params![id, version, scope.workspace, scope.environment],
            |row| row.get::<_, String>(0),
        )
        .optional()?
    else {
        return Ok(None);
    };
    let saved: Record = serde_json::from_str(&json)?;
    if saved.id != id
        || saved.scope != scope
        || saved.kind != current.kind
        || saved.version != version
        || saved.validated()? != saved
    {
        return Err(Error::Damaged);
    }
    Ok(Some(saved))
}

fn passage_bounds(body: &str, quote: &str, occurrence: usize) -> Result<(usize, usize)> {
    if quote.trim().is_empty() || quote.len() > 65536 {
        return Err(Error::Invalid("引用内容为空或过长"));
    }
    let (pos, found) = body
        .match_indices(quote)
        .nth(occurrence)
        .ok_or(Error::Invalid("选段与指定版本不匹配"))?;
    Ok((pos, pos + found.len()))
}

impl Store {
    pub fn version(&self, scope: Scope, id: u64, version: u64) -> Result<Option<Record>> {
        version_at(&self.db, scope, id, version)
    }
    pub fn compare(
        &self,
        scope: Scope,
        id: u64,
        from_version: u64,
        to_version: u64,
    ) -> Result<Delta> {
        let from = self
            .version(scope, id, from_version)?
            .ok_or(Error::Conflict)?;
        let to = self
            .version(scope, id, to_version)?
            .ok_or(Error::Conflict)?;
        Ok(Delta::between(&from, &to))
    }
    /// Return only the historical versions containing a literal text match.
    /// A caller can group these with current results without overwriting them.
    pub fn prior_matches(
        &self,
        scope: Scope,
        query: &str,
        limit: usize,
    ) -> Result<Vec<(u64, u64)>> {
        let query = query.trim();
        if query.is_empty() || query.len() > 4096 || limit > 1000 {
            return Err(Error::Invalid("历史版本搜索范围"));
        }
        let mut stmt = self.db.prepare_cached(
            "SELECT v.id,v.version FROM records r JOIN revisions v ON r.id=v.id
              WHERE r.workspace=?1 AND r.environment=?2 AND r.purging=0
              AND (instr(lower(json_extract(v.payload,'$.body')),?3)>0
                 OR instr(lower(json_extract(v.payload,'$.title')),?3)>0)
              ORDER BY r.updated_ms DESC,r.id DESC,v.version DESC LIMIT ?4",
        )?;
        let rows = stmt.query_map(
            params![
                scope.workspace,
                scope.environment,
                query.to_ascii_lowercase(),
                limit
            ],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
}
