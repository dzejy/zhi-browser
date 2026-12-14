//! Explicit transfer of selected records between independent libraries. Never
//! restore a running browser session, active tasks, grants, credentials or routes.
use super::{ImportFormat, ImportPlan, ImportResult, ImportReview, InventoryItem, MAX_ROWS};
use crate::{
    ArchivePreview, ArchiveRelation, BackupPassword, Error, Kind, Record, Result, Scope,
    ScreenshotInfo, Store,
};
use rusqlite::{Connection, params};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, io::Read, path::Path};
use zeroize::{Zeroize, Zeroizing};

pub(super) struct Origin {
    preview: ArchivePreview,
    source: Scope,
    images: BTreeMap<usize, (u64, u64, ScreenshotInfo)>,
}

fn manifest(path: &Path, preview: &ArchivePreview) -> Result<InventoryItem> {
    let mut sha = Sha256::new();
    let cap = crate::backup::MAX_DB + 4096;
    let n = std::io::copy(
        &mut crate::local_path::read_handle(path)?.take(cap + 1),
        &mut sha,
    )?;
    let sha256 = format!("{:x}", sha.finalize());
    if n > cap || sha256 != preview.fingerprint {
        return Err(Error::Changed);
    }
    Ok(InventoryItem {
        relative: "加密资料副本.zhibackup".to_string(),
        bytes: n,
        sha256,
    })
}

impl ImportPlan {
    pub(super) fn verify_portable(&self) -> Result<()> {
        let origin = self.portable.as_ref().ok_or(Error::Denied)?;
        if self.manifest.as_slice() != [manifest(&self.source, &origin.preview)?] {
            return Err(Error::Changed);
        }
        Ok(())
    }

    pub(super) fn check_portable_destination(&self, db: &Connection) -> Result<()> {
        if let Some(origin) = &self.portable
            && crate::backup::relation(db, &origin.preview)? != ArchiveRelation::Independent
        {
            return Err(Error::Denied);
        }
        Ok(())
    }

    pub fn archive_scope(&self) -> Option<Scope> {
        self.portable.as_ref().map(|o| o.source)
    }

    pub fn archive_image(&self, index: usize) -> Option<&ScreenshotInfo> {
        Some(&self.portable.as_ref()?.images.get(&index)?.2)
    }

    pub(super) fn attach_portable(
        &self,
        db: &Connection,
        archive: &Store,
        index: usize,
        row: &Record,
    ) -> Result<()> {
        let origin = self.portable.as_ref().ok_or(Error::Denied)?;
        if let Some((id, version, info)) = origin.images.get(&index) {
            let data = Zeroizing::new(
                archive
                    .screenshot(origin.source, *id, *version)?
                    .ok_or(Error::Changed)?,
            );
            crate::screenshot::attach(db, row, &data, info)?;
        }
        Ok(())
    }
}

impl Drop for ImportPlan {
    fn drop(&mut self) {
        if self.portable.is_some() {
            for row in &mut self.records {
                row.title.zeroize();
                row.url.zeroize();
                row.body.zeroize();
                row.anchor.zeroize();
                row.folder.zeroize();
            }
        }
    }
}

impl Store {
    /// Return only the selected donor's visible, inert material. Metadata for
    /// attachments stays in the proposal. PNG bytes require reauthentication.
    pub fn archive_import_plan(
        &self,
        path: impl AsRef<Path>,
        key: &BackupPassword,
        preview: &ArchivePreview,
        scope: Scope,
        approved: bool,
    ) -> Result<ImportPlan> {
        if !approved || self.archive_relation(preview)? != ArchiveRelation::Independent {
            return Err(Error::Denied);
        }
        let (_, count) = preview
            .scopes
            .iter()
            .find(|(s, _)| *s == scope)
            .ok_or(Error::Denied)?;
        if *count > MAX_ROWS {
            return Err(Error::Invalid(
                "此身份超过单次迁移上限，请先使用独立副本核对",
            ));
        }
        let path = path.as_ref();
        let db = Self::review_archive(path, key, preview, true)?;
        let mut plan = ImportPlan {
            source: path.to_path_buf(),
            format: ImportFormat::Archive,
            manifest: vec![manifest(path, preview)?],
            records: Vec::new(),
            keys: Vec::new(),
            warnings: Vec::new(),
            legacy: None,
            account_seal: None,
            arc_entries: Vec::new(),
            part_sources: Vec::new(),
            parts: Vec::new(),
            completed: Default::default(),
            portable: Some(Origin {
                preview: preview.clone(),
                source: scope,
                images: BTreeMap::new(),
            }),
            skipped: 0,
        };
        plan.warn("仅复制所选书签、历史、文字和笔记图片。原记录不变。旧引用、修订、会话、任务、线路、权限及外部文件不随记录迁移。");
        let has_exclusions = db
            .db
            .query_row("PRAGMA user_version", [], |r| r.get::<_, u64>(0))?
            >= 2;
        let mut statement = db.db.prepare(
            "SELECT id,version,kind,title,url,body,folder,created_ms,updated_ms,host,anchor
             FROM records WHERE workspace=? AND environment=? AND purging=0 ORDER BY position,id",
        )?;
        let mut rows = statement.query(params![scope.workspace, scope.environment])?;
        while let Some(item) = rows.next()? {
            let id: u64 = item.get(0)?;
            let version: u64 = item.get(1)?;
            let kind = Kind::parse(item.get(2)?)?;
            if !matches!(
                kind,
                Kind::Bookmark
                    | Kind::History
                    | Kind::Note
                    | Kind::Source
                    | Kind::Excerpt
                    | Kind::Snapshot
            ) {
                plan.skipped += 1;
                continue;
            }
            let url: String = item.get(4)?;
            if has_exclusions {
                let stored: String = item.get(9)?;
                let host = url::Url::parse(&url)
                    .ok()
                    .and_then(|u| u.host_str().map(str::to_owned))
                    .unwrap_or_default();
                if crate::history::excluded(&db.db, scope, &stored)?
                    || (stored != host && crate::history::excluded(&db.db, scope, &host)?)
                {
                    plan.skip("已跳过原资料设备排除站点的内容".to_string());
                    continue;
                }
            }
            let mut entry = Record {
                kind,
                title: item.get(3)?,
                url,
                body: item.get(5)?,
                folder: item.get(6)?,
                created_ms: item.get(7)?,
                updated_ms: item.get(8)?,
                ..Default::default()
            };
            if matches!(kind, Kind::Source | Kind::Excerpt) {
                entry.anchor = item.get(10)?;
                entry.anchor = entry.portable_attribution();
            }
            let index = plan.records.len();
            // Stable across full backups and later revisions of the same note.
            let identity = format!(
                "{}/{}/{}/{}",
                preview.info.identity, scope.workspace, scope.environment, id
            );
            plan.add(&identity, entry)?;
            if plan.records.len() > index
                && matches!(kind, Kind::Note | Kind::Snapshot)
                && let Some(image) = db.screenshot_info(scope, id, version)?
            {
                plan.portable
                    .as_mut()
                    .ok_or(Error::Damaged)?
                    .images
                    .insert(index, (id, version, image));
            }
        }
        if plan.skipped + plan.records.len() != *count {
            return Err(Error::Changed);
        }
        plan.verify()?;
        Ok(plan)
    }

    /// An ordinary import call cannot commit this protected plan. Prompt for
    /// the password again, recheck the source, and bind the exact destination.
    pub fn import_archive_approved(
        &mut self,
        scope: Scope,
        plan: &ImportPlan,
        selected: &[usize],
        expected: &ImportReview,
        key: &BackupPassword,
    ) -> Result<ImportResult> {
        let origin = plan.portable.as_ref().ok_or(Error::Denied)?;
        let source = Self::review_archive(&plan.source, key, &origin.preview, true)?;
        self.import_checked(scope, plan, selected, Some(expected), Some(&source))
    }
}
