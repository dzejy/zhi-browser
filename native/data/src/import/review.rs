//! The same transaction that applies an approved selection reproduces its
//! preview. A changed destination is treated the same as a changed source.
use super::{ImportPlan, MAX_ROWS};
use crate::{Error, Kind, Result, Scope, Store, history::excluded, model::link_hash};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap};
use url::Url;

const SAMPLE: usize = 16;
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub enum ImportIssueKind {
    Duplicate,
    Different,
    Removed,
    Excluded,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ImportIssue {
    pub index: usize,
    pub reason: ImportIssueKind,
    pub existing: Option<u64>,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ImportReview {
    pub scope: Scope,
    pub seal: String,
    pub selected: usize,
    pub eligible: usize,
    pub duplicates: usize,
    /// A subset of duplicates whose saved fields differ from the source.
    pub different: usize,
    pub removed: usize,
    pub excluded: usize,
    pub sample: Vec<ImportIssue>,
    // One ASCII byte per source row at most, with no URLs or destination
    // record IDs. The UI can paginate the complete set without sending
    // 100,000 structures across the storage channel.
    #[serde(default)]
    reasons: String,
}
impl ImportReview {
    pub fn issues(&self) -> impl Iterator<Item = (usize, ImportIssueKind)> + '_ {
        self.reasons.bytes().enumerate().filter_map(|(i, b)| {
            Some((
                i,
                match b {
                    b'd' => ImportIssueKind::Duplicate,
                    b'c' => ImportIssueKind::Different,
                    b'r' => ImportIssueKind::Removed,
                    b'x' => ImportIssueKind::Excluded,
                    _ => return None,
                },
            ))
        })
    }

    fn issue(&mut self, index: usize, reason: ImportIssueKind, existing: Option<u64>) {
        // analyze visits the sorted, distinct source indices once.
        self.reasons
            .extend(std::iter::repeat_n('.', index - self.reasons.len()));
        self.reasons.push(match reason {
            ImportIssueKind::Duplicate => 'd',
            ImportIssueKind::Different => 'c',
            ImportIssueKind::Removed => 'r',
            ImportIssueKind::Excluded => 'x',
        });
        match reason {
            ImportIssueKind::Duplicate => self.duplicates += 1,
            ImportIssueKind::Different => {
                self.duplicates += 1;
                self.different += 1;
            }
            ImportIssueKind::Removed => self.removed += 1,
            ImportIssueKind::Excluded => self.excluded += 1,
        }
        if self.sample.len() < SAMPLE {
            self.sample.push(ImportIssue {
                index,
                reason,
                existing,
            });
        }
    }
}
pub(super) fn analyze(
    db: &Connection,
    s: Scope,
    plan: &ImportPlan,
    selected: &[usize],
) -> Result<(ImportReview, Vec<usize>)> {
    plan.check_portable_destination(db)?;
    if selected.len() > MAX_ROWS || selected.iter().any(|i| *i >= plan.records.len()) {
        return Err(Error::Invalid("选择已失效"));
    }
    let indices = selected.iter().copied().collect::<BTreeSet<_>>();
    let mut out = ImportReview {
        scope: s,
        seal: String::new(),
        selected: indices.len(),
        eligible: 0,
        duplicates: 0,
        different: 0,
        removed: 0,
        excluded: 0,
        sample: Vec::new(),
        reasons: String::new(),
    };
    let mut digest = Sha256::new();
    let (device, epoch): (String, u64) = db.query_row(
        "SELECT identity,erase_epoch FROM profile WHERE singleton=1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    digest.update(serde_json::to_vec(&(
        device,
        epoch,
        s,
        plan.format,
        &plan.manifest,
        &plan.parts,
    ))?);
    let mut accepted = Vec::new();
    let mut keys = HashMap::<&str, usize>::new();
    let mut links = HashMap::<(Kind, &str), usize>::new();
    let mut removed=db.prepare_cached("SELECT EXISTS(SELECT 1 FROM removed WHERE workspace=? AND environment=? AND import_key IN (?,?))")?;
    let mut by_key = db.prepare_cached(
        "SELECT id,version,title=?1 AND url=?2 AND body=?3 AND anchor=?4 AND folder=?5
        FROM records WHERE workspace=?6 AND environment=?7 AND import_key=?8 AND purging=0 LIMIT 1",
    )?;
    let mut by_link=db.prepare_cached("SELECT id,version,title=?1 AND folder=?2 FROM records
        WHERE workspace=?3 AND environment=?4 AND kind=?5 AND url=?6 AND purging=0 ORDER BY id LIMIT 1")?;
    for index in indices {
        let key = plan.keys[index].as_str();
        let row = &plan.records[index];
        let link = matches!(row.kind, Kind::History | Kind::Bookmark);
        digest.update((index as u64).to_le_bytes());
        digest.update(key.as_bytes());
        let host = Url::parse(&row.url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_owned))
            .unwrap_or_default();
        if excluded(db, s, &host)? {
            digest.update([1]);
            out.issue(index, ImportIssueKind::Excluded, None);
            continue;
        }
        let url_key = link_hash(row.kind as i64, &row.url);
        if removed.query_row(params![s.workspace, s.environment, key, url_key], |r| {
            r.get::<_, bool>(0)
        })? {
            digest.update([2]);
            out.issue(index, ImportIssueKind::Removed, None);
            continue;
        }
        let existing = by_key
            .query_row(
                params![
                    row.title,
                    row.url,
                    row.body,
                    row.anchor,
                    row.folder,
                    s.workspace,
                    s.environment,
                    key
                ],
                |r| {
                    Ok((
                        r.get::<_, u64>(0)?,
                        r.get::<_, u64>(1)?,
                        r.get::<_, bool>(2)?,
                    ))
                },
            )
            .optional()?;
        let existing = if existing.is_none() && link {
            by_link
                .query_row(
                    params![
                        row.title,
                        row.folder,
                        s.workspace,
                        s.environment,
                        row.kind as i64,
                        row.url
                    ],
                    |r| {
                        Ok((
                            r.get::<_, u64>(0)?,
                            r.get::<_, u64>(1)?,
                            r.get::<_, bool>(2)?,
                        ))
                    },
                )
                .optional()?
        } else {
            existing
        };
        if let Some((id, version, same)) = existing {
            let same = if same
                && plan.archive_scope().is_some()
                && matches!(row.kind, Kind::Note | Kind::Snapshot)
            {
                crate::screenshot::info(db, s, id, version)?.as_ref() == plan.archive_image(index)
            } else {
                same
            };
            digest.update([3, u8::from(same)]);
            digest.update(id.to_le_bytes());
            digest.update(version.to_le_bytes());
            out.issue(
                index,
                if same {
                    ImportIssueKind::Duplicate
                } else {
                    ImportIssueKind::Different
                },
                Some(id),
            );
            continue;
        }
        if let Some(first) = keys
            .get(key)
            .or_else(|| links.get(&(row.kind, row.url.as_str())))
        {
            let old = &plan.records[*first];
            let same = old.title == row.title
                && old.url == row.url
                && old.folder == row.folder
                && old.body == row.body
                && old.anchor == row.anchor;
            digest.update([4, u8::from(same)]);
            out.issue(
                index,
                if same {
                    ImportIssueKind::Duplicate
                } else {
                    ImportIssueKind::Different
                },
                None,
            );
            continue;
        }
        keys.insert(key, index);
        if link {
            links.insert((row.kind, row.url.as_str()), index);
        }
        digest.update([5]);
        accepted.push(index);
    }
    out.eligible = accepted.len();
    out.seal = format!("{:x}", digest.finalize());
    Ok((out, accepted))
}

impl Store {
    pub fn review_import(
        &self,
        s: Scope,
        plan: &ImportPlan,
        selected: &[usize],
    ) -> Result<ImportReview> {
        plan.verify()?;
        let tx = self.db.unchecked_transaction()?;
        let (review, _) = analyze(&tx, s, plan, selected)?;
        tx.commit()?;
        Ok(review)
    }
}
