//! Offline import. The preview owns a sealed list of candidate records. Apply
//! accepts indices into that list, never new URLs, executable commands or paths.
mod arc;
mod legacy;
mod local_storage;
mod parts;
mod portable;
mod review;
pub use arc::ArcEntry;
pub use parts::{LegacyFileCheck, LegacyPart, PartStatus};
pub use review::{ImportIssue, ImportIssueKind, ImportReview};

use crate::model::{hash, now_ms};
use crate::store::write_record;
use crate::{Error, Kind, Record, Result, Scope, Store};
pub use legacy::{
    LegacyCommand, LegacyGroup, LegacyLayout, LegacyLink, LegacyTab, LegacyWorkspace,
};
use rusqlite::{TransactionBehavior, params};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
};

const LIMIT: u64 = 128 * 1024 * 1024;
const MAX_ROWS: usize = 100_000;
const FILES: &[&str] = &[
    "browser-data/history.sqlite",
    "browser-data/history.sqlite-wal",
    "browser-data/history.sqlite-journal",
    "browser-data/history.json",
    "browser-data/bookmarks.json",
    "browser-data/preferences.json",
    "browser-data/settings.json",
    "browser-data/session.json",
    "browser-data/downloads.json",
    "browser-data/download-sites.json",
    "browser-data/personal-rules.json",
    "hibernation.json",
    "themes/_registry.json",
    "downloads.json",
    "workspaces.json",
    "quick-notes.json",
    "custom-commands.json",
    "extension-registry.json",
    "shortcuts.json",
    "web-panels.json",
    "userscripts/scripts.json",
    "zhi-home-export.json",
];

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize)]
pub enum ImportFormat {
    Arc,
    Zhi4,
    Archive,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InventoryItem {
    pub relative: String,
    pub bytes: u64,
    pub sha256: String,
}

pub struct ImportPlan {
    source: PathBuf,
    format: ImportFormat,
    manifest: Vec<InventoryItem>,
    records: Vec<Record>,
    keys: Vec<String>,
    warnings: Vec<String>,
    legacy: Option<LegacyLayout>,
    account_seal: Option<String>,
    arc_entries: Vec<ArcEntry>,
    part_sources: Vec<parts::Source>,
    parts: Vec<LegacyPart>,
    // Complete records in 4.0 have no trusted file digest. Do not retain
    // a path or use an ETag as a checksum.
    completed: BTreeMap<usize, (u64, u64)>,
    portable: Option<portable::Origin>,
    skipped: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ImportResult {
    pub batch: String,
    pub inserted: usize,
    pub duplicates: usize,
    pub removed: usize,
    pub excluded: usize,
    pub different: usize,
    pub seal: String,
}
#[derive(Clone, Debug, Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct ImportBatch {
    pub batch: String,
    pub format: String,
    pub created_ms: i64,
    pub count: usize,
}

type Files = BTreeMap<String, Vec<u8>>;

fn ordinary(path: &Path) -> Result<bool> {
    let md = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.into()),
    };
    if md.file_type().is_symlink() {
        return Err(Error::Denied);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if md.file_attributes() & 0x400 != 0 {
            return Err(Error::Denied);
        }
    }
    Ok(true)
}

fn load(source: &Path, format: ImportFormat) -> Result<(Files, Vec<InventoryItem>)> {
    crate::local_path::check(source)?;
    let mut paths = Vec::new();
    if !ordinary(source)? {
        return Err(Error::Changed);
    }
    match format {
        ImportFormat::Archive => return Err(Error::Denied),
        ImportFormat::Arc => paths.push(("Arc Data Export.md".to_owned(), source.to_owned())),
        ImportFormat::Zhi4 => {
            for name in [
                "browser-data",
                "userscripts",
                "themes",
                "Local Storage",
                "Local Storage/leveldb",
            ] {
                if !ordinary(&source.join(name))? {
                    continue;
                }
                if !source.join(name).is_dir() {
                    return Err(Error::Invalid("旧资料目录"));
                }
            }
            for name in FILES {
                let path = source.join(name);
                if ordinary(&path)? {
                    paths.push((name.to_string(), path))
                }
            }
            let dir = source.join("Local Storage/leveldb");
            if dir.is_dir() {
                for item in fs::read_dir(dir)? {
                    let item = item?;
                    let name = item.file_name().to_string_lossy().into_owned();
                    if !local_storage::is_db_file(&name) {
                        continue;
                    }
                    if !ordinary(&item.path())? {
                        return Err(Error::Changed);
                    }
                    paths.push((format!("Local Storage/leveldb/{name}"), item.path()));
                    if paths.len() > 4096 {
                        return Err(Error::Invalid("本地存储文件过多"));
                    }
                }
            }
        }
    }
    paths.sort();
    let mut remaining = LIMIT;
    let mut listing = Vec::new();
    let mut files = Files::new();
    for (name, path) in paths {
        let mut data = Vec::new();
        let file = crate::local_path::read_handle(&path)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() || metadata.len() > remaining {
            return Err(Error::Invalid("源文件无效或超过 128 MiB"));
        }
        file.take(remaining + 1).read_to_end(&mut data)?;
        if data.len() as u64 != metadata.len() {
            return Err(Error::Changed);
        }
        remaining -= data.len() as u64;
        listing.push(InventoryItem {
            relative: name.clone(),
            bytes: data.len() as u64,
            sha256: hash(&data),
        });
        files.insert(name, data);
    }
    Ok((files, listing))
}

impl ImportPlan {
    pub fn preview(source: impl AsRef<Path>) -> Result<Self> {
        let source = source.as_ref().to_path_buf();
        crate::local_path::check(&source)?;
        if !ordinary(&source)? {
            return Err(Error::Invalid("找不到资料副本"));
        }
        let format = if source.is_dir() {
            ImportFormat::Zhi4
        } else if source
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("md"))
        {
            ImportFormat::Arc
        } else {
            return Err(Error::Invalid("请选择旧版资料副本目录或 Arc Markdown 文件"));
        };
        let (files, manifest) = load(&source, format)?;
        let mut p = Self {
            source,
            format,
            manifest,
            records: Vec::new(),
            keys: Vec::new(),
            warnings: Vec::new(),
            legacy: None,
            account_seal: None,
            arc_entries: Vec::new(),
            part_sources: Vec::new(),
            parts: Vec::new(),
            completed: BTreeMap::new(),
            portable: None,
            skipped: 0,
        };
        match format {
            ImportFormat::Archive => return Err(Error::Denied),
            ImportFormat::Arc => arc::parse(
                &mut p,
                files.get("Arc Data Export.md").ok_or(Error::Changed)?,
            )?,
            ImportFormat::Zhi4 => legacy::parse(&mut p, &files)?,
        };
        drop(files);
        p.parts = parts::inventory(&p)?;
        if !p.parts.is_empty() {
            let incomplete = p
                .parts
                .iter()
                .filter(|f| f.status != PartStatus::Checked)
                .count();
            p.warn(format!(
                "已盘点 {} 个旧版分片位置，{incomplete} 个缺失、未完成或无法核实。不会接管或续写。",
                p.parts.len()
            ));
        }
        p.verify()?;
        Ok(p)
    }

    pub fn format(&self) -> ImportFormat {
        self.format
    }
    pub fn manifest(&self) -> &[InventoryItem] {
        &self.manifest
    }
    pub fn records(&self) -> &[Record] {
        &self.records
    }
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }
    pub fn skipped(&self) -> usize {
        self.skipped
    }
    pub fn legacy(&self) -> Option<&LegacyLayout> {
        self.legacy.as_ref()
    }
    pub fn arc_entries(&self) -> &[ArcEntry] {
        &self.arc_entries
    }
    pub fn legacy_parts(&self) -> &[LegacyPart] {
        &self.parts
    }

    pub fn verify(&self) -> Result<()> {
        if self.format == ImportFormat::Archive {
            return self.verify_portable();
        }
        if load(&self.source, self.format)?.1 != self.manifest
            || parts::inventory(self)? != self.parts
            || (self.format == ImportFormat::Zhi4
                && legacy::account_seal(&self.source)? != self.account_seal)
        {
            return Err(Error::Changed);
        }
        Ok(())
    }
    fn warn(&mut self, message: impl Into<String>) {
        if self.format == ImportFormat::Arc || self.warnings.len() < 128 {
            self.warnings.push(message.into())
        } else if self.warnings.len() == 128 {
            self.warnings.push("更多异常已合并，请核对跳过总数".into())
        }
    }
    fn skip(&mut self, message: impl Into<String>) {
        self.skipped += 1;
        self.warn(message)
    }
    fn add(&mut self, key: &str, mut item: Record) -> Result<()> {
        if self.records.len() >= MAX_ROWS {
            return Err(Error::Invalid("待导入数量过多"));
        }
        item.position = self.records.len() as i64;
        match item.validated() {
            Ok(v) => {
                if item.url != v.url {
                    self.warn("网址中的敏感查询字段已移除")
                }
                self.keys
                    .push(hash(format!("{:?}/{:?}/{key}", self.format, item.kind)));
                self.records.push(v);
            }
            Err(_) => self.skip(format!(
                "第 {} 条记录无效或不允许迁移",
                self.records.len() + self.skipped + 1
            )),
        }
        Ok(())
    }
}

impl Store {
    pub fn import_batches(&self, s: Scope) -> Result<Vec<ImportBatch>> {
        self.import_batch_page(s, 0, 100)
    }
    pub fn import_batch_page(
        &self,
        s: Scope,
        offset: usize,
        limit: usize,
    ) -> Result<Vec<ImportBatch>> {
        if !(1..=100).contains(&limit) || offset > i64::MAX as usize {
            return Err(Error::Invalid("导入记录的页码或数量不合法"));
        }
        let mut stmt = self.db.prepare(
            "SELECT batch,format,created_ms,count FROM imports WHERE workspace=? AND environment=?
             ORDER BY created_ms DESC,rowid DESC LIMIT ? OFFSET ?",
        )?;
        let rows = stmt.query_map(params![s.workspace, s.environment, limit, offset], |r| {
            Ok(ImportBatch {
                batch: r.get(0)?,
                format: r.get(1)?,
                created_ms: r.get(2)?,
                count: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
    pub fn import(
        &mut self,
        scope: Scope,
        plan: &ImportPlan,
        selected: &[usize],
    ) -> Result<ImportResult> {
        self.import_checked(scope, plan, selected, None, None)
    }
    pub fn import_approved(
        &mut self,
        scope: Scope,
        plan: &ImportPlan,
        selected: &[usize],
        expected: &ImportReview,
    ) -> Result<ImportResult> {
        self.import_checked(scope, plan, selected, Some(expected), None)
    }
    fn import_checked(
        &mut self,
        scope: Scope,
        plan: &ImportPlan,
        selected: &[usize],
        expected: Option<&ImportReview>,
        source: Option<&Store>,
    ) -> Result<ImportResult> {
        if source.is_some() != plan.portable.is_some() {
            return Err(Error::Denied);
        }
        if selected.is_empty() && expected.is_none() {
            return Ok(ImportResult::default());
        }
        plan.verify()?;
        let t = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (review, indices) = review::analyze(&t, scope, plan, selected)?;
        if expected.is_some_and(|e| e != &review) {
            return Err(Error::Changed);
        }
        let batch: String = t.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
        let mut report = ImportResult {
            duplicates: review.duplicates,
            removed: review.removed,
            excluded: review.excluded,
            different: review.different,
            seal: review.seal,
            ..Default::default()
        };
        for index in indices {
            let key = &plan.keys[index];
            let mut row = plan.records[index].clone();
            row.scope = scope;
            let row = write_record(&t, &row, Some((key, &batch)))?;
            if let Some(archive) = source {
                plan.attach_portable(&t, archive, index, &row)?;
            }
            report.inserted += 1;
        }
        if report.inserted != review.eligible {
            return Err(Error::Damaged);
        }
        if report.inserted > 0 {
            t.execute("INSERT INTO imports(batch,format,workspace,environment,created_ms,count) VALUES(?,?,?,?,?,?)",
                params![batch,format!("{:?}",plan.format),scope.workspace,scope.environment,now_ms(),report.inserted])?;
            report.batch = batch.clone();
        }
        let inserted=t.query_row("SELECT count(*) FROM records WHERE batch=? AND workspace=? AND environment=? AND purging=0",
            params![batch,scope.workspace,scope.environment],|r|r.get::<_,usize>(0))?;
        if inserted != report.inserted {
            return Err(Error::Damaged);
        }
        // Detect edits made while the user was looking at the preview or during conversion.
        plan.verify()?;
        t.commit()?;
        Ok(report)
    }

    /// Undo only records from this explicit batch; never erase subsequent edits.
    pub fn undo_import(&mut self, s: Scope, batch: &str) -> Result<usize> {
        self.undo_import_detailed(s, batch).map(|ids| ids.len())
    }

    /// The IDs are read and revoked in one write transaction, so every window
    /// can invalidate precisely this batch, even if its initiator has closed.
    pub fn undo_import_detailed(&mut self, s: Scope, batch: &str) -> Result<Vec<u64>> {
        let t = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let ids = params![batch, s.workspace, s.environment];
        let exists = t.query_row(
            "SELECT EXISTS(SELECT 1 FROM imports WHERE batch=? AND workspace=? AND environment=?)",
            ids,
            |r| r.get::<_, bool>(0),
        )?;
        if !exists || t.query_row("SELECT EXISTS(SELECT 1 FROM records WHERE batch=? AND workspace=? AND environment=? AND (version<>1 OR purging=1))",ids,|r|r.get::<_,bool>(0))? {
            return Err(Error::Conflict)
        }
        let removed = {
            let mut list = t.prepare(
                "SELECT id FROM records WHERE batch=? AND workspace=? AND environment=? ORDER BY id",
            )?;
            let rows = list.query_map(ids, |r| r.get::<_, u64>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        // Detach references using the same revocation trigger as a deletion.
        // An undo is reversible. Do not create deletion tombstones for it.
        if t.execute(
            "UPDATE records SET purging=1 WHERE batch=? AND workspace=? AND environment=?",
            ids,
        )? != removed.len()
        {
            return Err(Error::Conflict);
        }
        let count = t.execute(
            "DELETE FROM records WHERE batch=? AND workspace=? AND environment=?",
            ids,
        )?;
        if count != removed.len() {
            return Err(Error::Conflict);
        }
        t.execute(
            "DELETE FROM imports WHERE batch=? AND workspace=? AND environment=?",
            ids,
        )?;
        t.execute(
            "UPDATE profile SET erase_epoch=erase_epoch+1,pending_checkpoint=1 WHERE singleton=1",
            [],
        )?;
        t.commit()?;
        // The delete is already committed. A busy checkpoint is recorded in
        // the profile and retried on open. Never lose the revocation receipt.
        let _ = self.finish_cleanup();
        Ok(removed)
    }
}
