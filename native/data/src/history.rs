//! History limits are opt-in. Passive logging never evicts a user's data, and
//! only exact, versioned history rows selected by a person may be purged here.
use crate::{
    Error, Kind, Record, Result, Scope, Store,
    model::now_ms,
    store::{revoke_marked, write_record},
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use url::{Host, Url};

pub const HISTORY_PAGE: usize = 48;
const DAY: i64 = 86_400_000;
const SIZE: &str = "length(CAST(title AS BLOB))+length(CAST(url AS BLOB))+length(CAST(body AS BLOB))+length(CAST(anchor AS BLOB))+length(CAST(folder AS BLOB))";
const RULES: &str = "CREATE TABLE history_limits(
    workspace INTEGER NOT NULL, environment INTEGER NOT NULL, host TEXT NOT NULL,
    days INTEGER NOT NULL CHECK(days BETWEEN 0 AND 36500),
    bytes INTEGER NOT NULL CHECK(bytes>=0),
    used INTEGER NOT NULL CHECK(used>=0),
    PRIMARY KEY(workspace,environment,host)
) STRICT, WITHOUT ROWID;
PRAGMA user_version=3;";

// A permissioned history write must not scan the entire profile on every
// navigation. Maintain byte usage in the same transaction as the FTS changes.
pub(crate) fn install_rules(db: &Connection) -> Result<()> {
    db.execute_batch(RULES)?;
    let adjust = |row: &str, sign: &str| {
        let bytes = ["title", "url", "body", "anchor", "folder"]
            .iter()
            .map(|field| format!("length(CAST({row}.{field} AS BLOB))"))
            .collect::<Vec<_>>()
            .join("+");
        format!(
            "UPDATE history_limits SET used=used {sign} ({bytes})
            WHERE workspace={row}.workspace AND environment={row}.environment
            AND host IN ('',rtrim({row}.host,'.')) AND {row}.kind=2 AND {row}.purging=0;"
        )
    };
    let add = adjust("new", "+");
    let remove = adjust("old", "-");
    db.execute_batch(&format!(
        "CREATE TRIGGER history_added AFTER INSERT ON records WHEN new.kind=2 BEGIN {add} END;
         CREATE TRIGGER history_changed AFTER UPDATE ON records WHEN old.kind=2 OR new.kind=2
             BEGIN {remove} {add} END;
         CREATE TRIGGER history_removed AFTER DELETE ON records WHEN old.kind=2 BEGIN {remove} END;"
    ))?;
    Ok(())
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct HistoryRule {
    /// Age threshold for review, never an implicit delete.
    pub days: u32,
    /// A zero ceiling means unrestricted logging.
    pub bytes: u64,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct HistoryItem {
    pub id: u64,
    pub version: u64,
    pub title: String,
    pub host: String,
    pub updated_ms: i64,
    pub bytes: u64,
    pub expired: bool,
    pub expires_after: u32,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct HistoryReview {
    pub scope: Scope,
    /// Empty for the entire scope. Subdomains are separate hosts.
    pub host: String,
    pub rule: HistoryRule,
    pub scope_rule: HistoryRule,
    pub scope_limit_reached: bool,
    pub share_allowed: bool,
    pub share_revision: u64,
    pub excluded: bool,
    pub excluded_sites: Vec<String>,
    pub limited_sites: Vec<String>,
    pub history_count: usize,
    pub history_bytes: u64,
    pub saved_count: usize,
    pub saved_bytes: u64,
    pub revision_bytes: u64,
    pub pending_cleanup: bool,
    pub offset: usize,
    pub rows: Vec<HistoryItem>,
}

pub fn history_host(raw: &str) -> Result<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(String::new());
    }
    if raw.len() > 512
        || raw.contains(['/', '\\', '?', '#', '%', '@'])
        || raw.chars().any(char::is_whitespace)
    {
        return Err(Error::Invalid("请只填写域名或 IP 地址"));
    }
    let host = Host::parse(raw)
        .map_err(|_| Error::Invalid("站点地址"))?
        .to_string();
    let host = host.trim_end_matches('.');
    if host.is_empty() || host.contains("..") || host.starts_with('.') || host.contains('*') {
        return Err(Error::Invalid("站点地址"));
    }
    Ok(host.to_owned())
}

fn has_rules(db: &Connection) -> Result<bool> {
    Ok(db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? >= 3)
}
fn rule(db: &Connection, s: Scope, host: &str) -> Result<HistoryRule> {
    if !has_rules(db)? {
        return Ok(HistoryRule::default());
    }
    Ok(db
        .prepare_cached(
            "SELECT days,bytes FROM history_limits WHERE workspace=? AND environment=? AND host=?",
        )?
        .query_row(params![s.workspace, s.environment, host], |r| {
            Ok(HistoryRule {
                days: r.get(0)?,
                bytes: r.get(1)?,
            })
        })
        .optional()?
        .unwrap_or_default())
}
pub(crate) fn excluded(db: &Connection, s: Scope, host: &str) -> Result<bool> {
    if host.is_empty() {
        return Ok(false);
    }
    Ok(db.prepare_cached("SELECT EXISTS(SELECT 1 FROM exclusions WHERE workspace=? AND environment=? AND host=?)")?
        .query_row(params![s.workspace,s.environment,host.trim_end_matches('.')], |r| r.get(0))?)
}
fn totals(db: &Connection, s: Scope, host: &str, history: bool) -> Result<(usize, u64)> {
    let sql = format!(
        "SELECT count(*),coalesce(sum({SIZE}),0) FROM records
        WHERE workspace=? AND environment=? AND purging=0
        AND (?='' OR rtrim(host,'.')=?) AND kind {} 2",
        if history { "=" } else { "<>" }
    );
    Ok(db
        .prepare_cached(&sql)?
        .query_row(params![s.workspace, s.environment, host, host], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?)
}
fn list(db: &Connection, s: Scope, sql: &str) -> Result<Vec<String>> {
    Ok(db
        .prepare(sql)?
        .query_map(params![s.workspace, s.environment], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?)
}

impl Store {
    /// Recheck the committed origin, in the requested scope, at the time of
    /// a user-authorized read. A text-only note may have no origin.
    pub fn site_excluded(&self, s: Scope, raw: &str) -> Result<bool> {
        if raw.is_empty() {
            return Ok(false);
        }
        let checked = crate::safe_link(raw).map_err(|_| Error::Denied)?;
        let url = Url::parse(&checked).map_err(|_| Error::Denied)?;
        let host = history_host(url.host_str().ok_or(Error::Denied)?)?;
        if host.is_empty() {
            return Err(Error::Denied);
        }
        excluded(&self.db, s, &host)
    }

    /// Only the central passive visit writer uses this method. Malformed and
    /// private visits are errors. A matching block or capacity limit is a skip.
    pub fn save_history(&mut self, req: &Record) -> Result<Option<Record>> {
        if req.kind != Kind::History || req.id != 0 || req.version != 0 {
            return Err(Error::Invalid("仅允许新访问记录"));
        }
        let clean = req.validated()?;
        let url = Url::parse(&clean.url).map_err(|_| Error::Invalid("历史网址"))?;
        let host = history_host(url.host_str().ok_or(Error::Invalid("网址缺少主机"))?)?;
        if host.is_empty() {
            return Err(Error::Invalid("网址缺少主机"));
        }
        let s = req.scope;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if excluded(&tx, s, &host)? {
            return Ok(None);
        }
        let row = write_record(&tx, &clean, None)?;
        if has_rules(&tx)?
            && tx
                .prepare_cached(
                    "SELECT EXISTS(SELECT 1 FROM history_limits
            WHERE workspace=? AND environment=? AND host IN ('',?) AND bytes>0 AND used>bytes)",
                )?
                .query_row(params![s.workspace, s.environment, host], |r| {
                    r.get::<_, bool>(0)
                })?
        {
            // Roll back the visit, counters and the FTS changes together.
            return Ok(None);
        }
        tx.commit()?;
        Ok(Some(row))
    }

    /// An exclusion blocks future writes; removing past material always takes a
    /// separate review. A stale confirmation cannot flip a newer preference.
    pub fn exclude_site(&mut self, s: Scope, input: &str, exclude: bool) -> Result<()> {
        let host = history_host(input)?;
        if host.is_empty() {
            return Err(Error::Invalid("请输入一个确切的站点"));
        }
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let sql = if exclude {
            "INSERT OR IGNORE INTO exclusions(workspace,environment,host) VALUES(?,?,?)"
        } else {
            "DELETE FROM exclusions WHERE workspace=? AND environment=? AND host=?"
        };
        if tx.execute(sql, params![s.workspace, s.environment, host])? != 1 {
            return Err(Error::Conflict);
        }
        // An automatic rollback must not revive a permission the user removed.
        tx.execute(
            "UPDATE profile SET erase_epoch=erase_epoch+1 WHERE singleton=1",
            [],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn set_history_rule(
        &mut self,
        s: Scope,
        input: &str,
        expected: HistoryRule,
        next: HistoryRule,
    ) -> Result<()> {
        let host = history_host(input)?;
        if next.days > 36_500 || next.bytes > i64::MAX as u64 {
            return Err(Error::Invalid("保留天数或容量"));
        }
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if rule(&tx, s, &host)? != expected {
            return Err(Error::Conflict);
        }
        if next != expected {
            // Old readers must refuse to append through a policy they cannot enforce.
            if !has_rules(&tx)? {
                install_rules(&tx)?;
            }
            if next == HistoryRule::default() {
                tx.execute(
                    "DELETE FROM history_limits WHERE workspace=? AND environment=? AND host=?",
                    params![s.workspace, s.environment, host],
                )?;
            } else {
                let used = totals(&tx, s, &host, true)?.1;
                tx.execute("INSERT INTO history_limits(workspace,environment,host,days,bytes,used) VALUES(?,?,?,?,?,?)
                    ON CONFLICT(workspace,environment,host) DO UPDATE SET days=excluded.days, bytes=excluded.bytes,used=excluded.used",
                    params![s.workspace,s.environment,host,next.days,next.bytes,used])?;
            }
            tx.execute(
                "UPDATE profile SET erase_epoch=erase_epoch+1 WHERE singleton=1",
                [],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn history_review(&self, s: Scope, input: &str, offset: usize) -> Result<HistoryReview> {
        let host = history_host(input)?;
        let tx = self.db.unchecked_transaction()?;
        let scope_rule = rule(&tx, s, "")?;
        let rule = if host.is_empty() {
            scope_rule
        } else {
            rule(&tx, s, &host)?
        };
        let scope_limit_reached = scope_rule.bytes != 0 && tx.query_row(
            "SELECT used >= bytes FROM history_limits WHERE workspace=? AND environment=? AND host=''",
            params![s.workspace,s.environment], |r| r.get::<_,bool>(0))?;
        let excluded = excluded(&tx, s, &host)?;
        let excluded_sites = list(
            &tx,
            s,
            "SELECT host FROM exclusions WHERE workspace=? AND environment=? ORDER BY host",
        )?;
        let limited_sites = if has_rules(&tx)? {
            list(
                &tx,
                s,
                "SELECT host FROM history_limits WHERE workspace=? AND environment=? AND host<>'' ORDER BY host",
            )?
        } else {
            vec![]
        };
        let (history_count, history_bytes) = totals(&tx, s, &host, true)?;
        let (saved_count, text_bytes) = totals(&tx, s, &host, false)?;
        let saved_bytes = text_bytes.saturating_add(crate::screenshot::size(&tx, s, &host)?);
        let pending_cleanup = tx.query_row(
            "SELECT pending_checkpoint FROM profile WHERE singleton=1",
            [],
            |r| r.get::<_, bool>(0),
        )?;
        let revision_bytes = tx.query_row("SELECT coalesce(sum(length(CAST(revisions.payload AS BLOB))),0)
            FROM records JOIN revisions ON revisions.id=records.id WHERE workspace=? AND environment=?
            AND purging=0 AND (?='' OR rtrim(host,'.')=?)",
            params![s.workspace,s.environment,host,host], |r| r.get::<_,u64>(0))?;
        let offset = offset.min(history_count.saturating_sub(1)) / HISTORY_PAGE * HISTORY_PAGE;
        let now = now_ms();
        let threshold = if has_rules(&tx)? {
            "coalesce((SELECT min(days) FROM history_limits AS h
                WHERE h.workspace=records.workspace AND h.environment=records.environment
                AND h.host IN ('',rtrim(records.host,'.')) AND h.days>0),0)"
        } else {
            "0"
        };
        let rows = tx.prepare(&format!("SELECT id,version,substr(title,1,160),host,updated_ms,{SIZE},{threshold}
                FROM records WHERE workspace=? AND environment=? AND purging=0 AND kind=2 AND (?='' OR rtrim(host,'.')=?)
                ORDER BY updated_ms,id LIMIT ? OFFSET ?"))?
            .query_map(params![s.workspace,s.environment,host,host,HISTORY_PAGE,offset], |r| {
                let updated_ms = r.get(4)?;
                let expires_after:u32 = r.get(6)?;
                let before = now.saturating_sub(i64::from(expires_after) * DAY);
                Ok(HistoryItem { id:r.get(0)?, version:r.get(1)?, title:r.get(2)?, host:r.get(3)?,
                    updated_ms, bytes:r.get(5)?, expires_after, expired:expires_after != 0 && updated_ms < before })
            })?.collect::<rusqlite::Result<Vec<_>>>()?;
        let share_allowed = self.share_allowed(s)?;
        let share_revision = tx.query_row(
            "SELECT erase_epoch FROM profile WHERE singleton=1",
            [],
            |r| r.get(0),
        )?;
        tx.commit()?;
        Ok(HistoryReview {
            scope: s,
            host,
            rule,
            scope_rule,
            scope_limit_reached,
            share_allowed,
            share_revision,
            excluded,
            excluded_sites,
            limited_sites,
            history_count,
            history_bytes,
            saved_count,
            saved_bytes,
            revision_bytes,
            pending_cleanup,
            offset,
            rows,
        })
    }

    /// Recheck owner, kind and original version of every visible selection in
    /// one write transaction. An updated row aborts the whole selection.
    pub fn prune_history(&mut self, s: Scope, rows: &[(u64, u64)]) -> Result<Vec<u64>> {
        if rows.is_empty() || rows.len() > HISTORY_PAGE {
            return Err(Error::Invalid("请选择本页要清理的历史记录"));
        }
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for &(id, version) in rows {
            if tx
                .prepare_cached(
                    "UPDATE records SET purging=1 WHERE id=? AND version=? AND workspace=?
                AND environment=? AND kind=2 AND purging=0",
                )?
                .execute(params![id, version, s.workspace, s.environment])?
                != 1
            {
                return Err(Error::Conflict);
            }
        }
        revoke_marked(&tx)?;
        tx.commit()?;
        // Once committed, all windows must invalidate even if WAL truncation
        // has to wait for another local reader or the next launch.
        let _ = self.finish_cleanup();
        Ok(rows.iter().map(|&(id, _)| id).collect())
    }
}
