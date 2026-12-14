use super::{Error, Kind, Record, Result, Scope, Store, passage_bounds};
use crate::{
    safe_link,
    store::{lookup, revoke_marked, write_record},
};
use rusqlite::{Connection, TransactionBehavior, params};
use serde::Serialize;

/// A non-cloneable, single-use proposal. The host rechecks export rights at
/// confirmation; the destination gets no source ACL, tab, URL or hidden context.
pub struct SharePreview {
    from: Scope,
    to: Scope,
    source: u64,
    version: u64,
    text: String,
    start: usize,
    end: usize,
    authority: (String, u64),
}
impl SharePreview {
    pub fn from(&self) -> Scope {
        self.from
    }
    pub fn to(&self) -> Scope {
        self.to
    }
    pub fn text(&self) -> &str {
        &self.text
    }
    /// A user may shorten or replace a selection while the preview is
    /// visible. The exact original text must still be selected at approval.
    pub fn matches(&self, row: &Record, quote: &str) -> bool {
        row.id == self.source
            && row.scope == self.from
            && row.version == self.version
            && !row.private
            && !row.excluded
            && row.body.get(self.start..self.end) == Some(quote)
            && clean(quote).is_ok_and(|v| v == self.text)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CopyInfo {
    pub scope: Scope,
    pub id: u64,
    pub version: u64,
}
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct DeletionPreview {
    source: CopyInfo,
    copies: Vec<CopyInfo>,
    citations: usize,
    revisions: usize,
    screenshot_bytes: u64,
}
impl DeletionPreview {
    pub fn source(&self) -> &CopyInfo {
        &self.source
    }
    pub fn copies(&self) -> &[CopyInfo] {
        &self.copies
    }
    pub fn citations(&self) -> usize {
        self.citations
    }
    pub fn revisions(&self) -> usize {
        self.revisions
    }
    pub fn screenshot_bytes(&self) -> u64 {
        self.screenshot_bytes
    }
}

fn clean(raw: &str) -> Result<String> {
    let lower = raw.to_ascii_lowercase();
    if [
        "authorization:",
        "cookie:",
        "password=",
        "密码：",
        "令牌：",
        "bearer ",
        "api_key=",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
    {
        return Err(Error::Denied);
    }
    let mut out = String::new();
    for word in raw.split_inclusive(char::is_whitespace) {
        if let Some(at) = word.find("://") {
            let prefix = word[..at].to_ascii_lowercase();
            let start = if prefix.ends_with("https") {
                at - 5
            } else if prefix.ends_with("http") {
                at - 4
            } else {
                return Err(Error::Denied);
            };
            let url = word[start..].trim_end();
            safe_link(url)?;
            let base = url.split(['?', '#']).next().ok_or(Error::Denied)?;
            if base.matches("://").count() != 1 {
                return Err(Error::Denied);
            }
            out.push_str(&word[..start]);
            out.push_str(base);
            out.push_str(&word[start + url.len()..]);
        } else {
            out.push_str(word)
        }
    }
    Ok(out)
}
fn authority(db: &Connection) -> Result<(String, u64)> {
    Ok(db.query_row(
        "SELECT identity,erase_epoch FROM profile WHERE singleton=1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?)
}

fn valid_scope(scope: Scope) -> bool {
    (1..=i64::MAX as u64).contains(&scope.workspace)
        && (1..=i64::MAX as u64).contains(&scope.environment)
}

fn allowed(db: &Connection, scope: Scope) -> Result<bool> {
    if !valid_scope(scope) {
        return Err(Error::Denied);
    }
    match db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? {
        1..=4 => Ok(true),
        5 => Ok(db.query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM share_denials
            WHERE workspace=? AND environment=?)",
            params![scope.workspace, scope.environment],
            |r| r.get(0),
        )?),
        _ => Err(Error::Future),
    }
}

fn context(db: &Connection, scope: Scope, id: u64, version: u64) -> Result<Record> {
    let r = lookup(db, scope, id)?
        .filter(|row| row.version == version)
        .ok_or(Error::Conflict)?;
    if !allowed(db, scope)?
        || !matches!(r.kind, Kind::Source | Kind::Note | Kind::Excerpt)
        || db.query_row(
            "SELECT EXISTS(SELECT 1 FROM records r JOIN exclusions e
             ON e.workspace=r.workspace AND e.environment=r.environment
             AND e.host=rtrim(r.host,'.') WHERE r.id=?)",
            [id],
            |r| r.get::<_, bool>(0),
        )?
        || db.query_row(
            "SELECT EXISTS(SELECT 1 FROM excerpt_origins WHERE copy=?)",
            [id],
            |r| r.get::<_, bool>(0),
        )?
    {
        return Err(Error::Denied);
    }
    Ok(r)
}
fn preview(db: &Connection, scope: Scope, id: u64, version: u64) -> Result<DeletionPreview> {
    let row = lookup(db, scope, id)?
        .filter(|r| r.version == version)
        .ok_or(Error::Conflict)?;
    let source = CopyInfo {
        scope,
        id: row.id,
        version: row.version,
    };
    let revisions = db.query_row("SELECT count(*) FROM revisions WHERE id=?", [id], |r| {
        r.get(0)
    })?;
    let citations = db.query_row(
        "SELECT count(*) FROM citations WHERE source=?1 OR note=?1",
        [id],
        |r| r.get(0),
    )?;
    let mut q = db.prepare(
        "SELECT r.workspace,r.environment,r.id,r.version FROM excerpt_origins e
        JOIN records r ON r.id=e.copy WHERE e.source=? AND r.purging=0 ORDER BY r.id",
    )?;
    let copies = q
        .query_map([id], |r| {
            Ok(CopyInfo {
                scope: Scope {
                    workspace: r.get(0)?,
                    environment: r.get(1)?,
                },
                id: r.get(2)?,
                version: r.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(DeletionPreview {
        source,
        copies,
        citations,
        revisions,
        screenshot_bytes: crate::screenshot::info(db, scope, id, version)?.map_or(0, |v| v.bytes),
    })
}

impl Store {
    pub fn share_allowed(&self, scope: Scope) -> Result<bool> {
        allowed(&self.db, scope)
    }

    pub fn set_share_allowed(&mut self, scope: Scope, allow: bool) -> Result<()> {
        let (_, revision) = authority(&self.db)?;
        self.set_share_allowed_at(scope, allow, revision)
    }
    /// A stale switch cannot undo a later change, including a disable then
    /// re-enable sequence. The same epoch also prevents older backup replay.
    pub fn set_share_allowed_at(&mut self, scope: Scope, allow: bool, expected: u64) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if authority(&tx)?.1 != expected || allowed(&tx, scope)? == allow {
            return Err(Error::Conflict);
        }
        crate::screenshot::ensure_schema(&tx)?;
        if tx.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? == 4 {
            tx.execute_batch(
                "CREATE TABLE share_denials(
                workspace INTEGER NOT NULL CHECK(workspace>0),
                environment INTEGER NOT NULL CHECK(environment>0),
                PRIMARY KEY(workspace,environment)
            ) STRICT, WITHOUT ROWID;
            PRAGMA user_version=5;",
            )?;
        }
        let statement = if allow {
            "DELETE FROM share_denials WHERE workspace=? AND environment=?"
        } else {
            "INSERT INTO share_denials(workspace,environment) VALUES(?,?)"
        };
        if tx.execute(statement, params![scope.workspace, scope.environment])? != 1
            || tx.execute(
                "UPDATE profile SET erase_epoch=erase_epoch+1 WHERE singleton=1 AND erase_epoch=?",
                [expected],
            )? != 1
        {
            return Err(Error::Conflict);
        }
        tx.commit()?;
        Ok(())
    }

    pub fn preview_share(
        &self,
        from: Scope,
        to: Scope,
        input: &super::Reference,
        allow_export: bool,
    ) -> Result<SharePreview> {
        let preview = self.db.unchecked_transaction()?;
        if from == to || !allow_export || !allowed(&preview, to)? {
            return Err(Error::Denied);
        }
        let authority = authority(&preview)?;
        let row = context(&preview, from, input.source, input.version)?;
        let (start, end) = passage_bounds(&row.body, &input.quote, input.occurrence)?;
        let text = clean(&row.body[start..end])?;
        preview.commit()?;
        Ok(SharePreview {
            from,
            to,
            source: row.id,
            version: row.version,
            text,
            start,
            end,
            authority,
        })
    }
    pub fn confirm_share(
        &mut self,
        proposal: SharePreview,
        to: Scope,
        allow_export: bool,
        approved: bool,
    ) -> Result<Record> {
        if proposal.to != to || !allow_export || !approved {
            return Err(Error::Denied);
        }
        let t = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !allowed(&t, to)? {
            return Err(Error::Denied);
        }
        let row = context(&t, proposal.from, proposal.source, proposal.version)?;
        if authority(&t)? != proposal.authority {
            return Err(Error::Changed);
        }
        let original = row
            .body
            .get(proposal.start..proposal.end)
            .ok_or(Error::Changed)?;
        if clean(original)? != proposal.text {
            return Err(Error::Changed);
        }
        let copy = write_record(
            &t,
            &Record {
                scope: to,
                kind: Kind::Excerpt,
                title: "只读摘录".into(),
                body: proposal.text,
                ..Default::default()
            },
            None,
        )?;
        t.execute(
            "INSERT INTO excerpt_origins(copy,source,version) VALUES(?,?,?)",
            params![copy.id, row.id, row.version],
        )?;
        t.commit()?;
        Ok(copy)
    }
    pub fn deletion_preview(&self, scope: Scope, id: u64, version: u64) -> Result<DeletionPreview> {
        let t = self.db.unchecked_transaction()?;
        let out = preview(&t, scope, id, version)?;
        t.commit()?;
        Ok(out)
    }
    /// An empty copy selection preserves every independent copy.
    pub fn apply_deletion(
        &mut self,
        plan: DeletionPreview,
        authorized: &[CopyInfo],
    ) -> Result<usize> {
        let t = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let src = &plan.source;
        if preview(&t, src.scope, src.id, src.version)? != plan {
            return Err(Error::Changed);
        }
        if authorized.iter().any(|a| !plan.copies.contains(a)) {
            return Err(Error::Denied);
        }
        for row in authorized.iter().chain([src]) {
            if t.execute("UPDATE records SET purging=1 WHERE workspace=? AND environment=? AND id=? AND version=? AND purging=0",
                params![row.scope.workspace,row.scope.environment,row.id,row.version])?!=1{return Err(Error::Conflict)}
        }
        revoke_marked(&t)?;
        t.commit()?;
        let _ = self.finish_cleanup();
        Ok(1 + authorized.len())
    }
}
