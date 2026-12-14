//! Opt-in defaults are separate from running jobs and the browser session.
//! A change to the visible defaults never mutates an admitted request.
use super::{Category, Destination, Error, Path, PathBuf, Request, Result, Scope, files, http_url};
use crate::model::hash;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Organize {
    #[default]
    Flat,
    Type,
    Site,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Defaults {
    pub threads: usize,
    pub retries: usize,
    pub limit_kib: u64,
    pub organize: Organize,
}
impl Default for Defaults {
    fn default() -> Self {
        Self {
            threads: 4,
            retries: 2,
            limit_kib: 0,
            organize: Organize::Flat,
        }
    }
}
impl Defaults {
    pub fn validate(self) -> Result<Self> {
        if !(1..=8).contains(&self.threads)
            || self.retries > 5
            || self.limit_kib.checked_mul(1024).is_none()
        {
            return Err(Error::Invalid("默认分片、重试次数或每秒限速不在可用范围内"));
        }
        Ok(self)
    }

    /// Only copy numeric values and the known organization enum. Ignore old
    /// external program paths, destination paths, remembered hosts and headers.
    pub fn preview_legacy(self, old: &crate::LegacyLayout) -> (Self, Vec<String>) {
        let mut next = self;
        let mut notes = vec![];
        let prefs = &old.settings["personal"];
        let downloader = &old.settings["downloader"];
        if let Some(threads) = downloader["defaultThreads"].as_u64() {
            if (1..=8).contains(&threads) {
                next.threads = threads as usize;
            } else {
                notes.push("原分片数超出 1 到 8 片，保留当前值。".into());
            }
        }
        if let Some(retries) = prefs["retries"].as_u64() {
            if retries <= 5 {
                next.retries = retries as usize;
            } else {
                notes.push("原重试上限超过 5 次，保留当前值。".into());
            }
        }
        if let Some(limit) = prefs["bandwidth"].as_u64() {
            if limit.checked_mul(1024).is_some() {
                next.limit_kib = limit;
            } else {
                notes.push("原限速值过大，保留当前值。".into());
            }
        }
        match prefs["organize"].as_str() {
            Some("type") => next.organize = Organize::Type,
            Some("site") => next.organize = Organize::Site,
            Some("none") => next.organize = Organize::Flat,
            Some(_) => notes.push("无法识别旧分类方式，保留当前设置。".into()),
            None => {}
        }
        if let Some(n) = downloader["maxConcurrent"].as_u64() {
            notes.push(format!(
                "旧版并发 {n} 个任务。全局并发不随身份偏好切换，可在下载面板另行设置。"
            ));
        }
        if prefs["rememberPaths"] == true {
            notes.push("旧版启用了站点目录记忆。请为此身份单独选择需要记住的目录。".into());
        }
        (next, notes)
    }
}

fn folder(name: &str) -> &'static str {
    let ext = Path::new(name)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ext.as_str() {
        "exe" | "msi" | "dmg" | "apk" | "msix" | "deb" | "rpm" => "软件",
        "rtf" | "odt" => "文档",
        "tif" | "tiff" => "图片",
        "flv" => "视频",
        _ => match Category::classify("", name) {
            Category::Document => "文档",
            Category::Video => "视频",
            Category::Audio => "音频",
            Category::Image => "图片",
            Category::Archive => "压缩包",
            Category::Other => "其他",
        },
    }
}

impl Request {
    /// Pure path projection for confirmation. Never creates a folder, contacts
    /// the website or uses the response filename.
    pub fn organized_directory(&self) -> Result<PathBuf> {
        if !self.directory.is_absolute() {
            return Err(Error::Invalid("请选择完整的本机目录"));
        }
        let name = match self.organize {
            Organize::Flat => return Ok(self.directory.clone()),
            Organize::Type => folder(&self.name).to_owned(),
            Organize::Site => {
                let url = http_url(&self.url)?;
                let raw = url.host_str().ok_or(Error::Denied)?.trim_end_matches('.');
                if raw.is_empty() {
                    return Err(Error::Invalid("站点目录"));
                }
                raw.replace(':', "_")
            }
        };
        files::check_name(&name)?;
        Ok(self.directory.join(name))
    }

    pub(super) fn prepare_folder(&mut self) -> Result<()> {
        let _lease = crate::local_path::pin_directory(&self.directory)?;
        if self.organize == Organize::Flat {
            return Ok(());
        }
        let dir = self.organized_directory()?;
        crate::local_path::check(&dir)?;
        if !dir.try_exists()? {
            std::fs::create_dir(&dir)?;
        }
        files::directory(&dir)?;
        self.directory = dir;
        // A restart uses the resolved location without another subdirectory.
        self.organize = Organize::Flat;
        Ok(())
    }
}

pub(super) fn read(db: &Connection, s: Scope) -> Result<Defaults> {
    let exists: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema
        WHERE type='table' AND name='transfer_defaults')",
        [],
        |r| r.get(0),
    )?;
    if !exists {
        return Ok(Defaults::default());
    }
    let saved = db
        .query_row(
            "SELECT payload,sha256 FROM transfer_defaults WHERE workspace=? AND environment=?",
            params![s.workspace, s.environment],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()?;
    let Some((raw, sha)) = saved else {
        return Ok(Defaults::default());
    };
    if raw.len() > 1024 || hash(&raw) != sha {
        return Err(Error::Damaged);
    }
    serde_json::from_str::<Defaults>(&raw)?.validate()
}

pub(super) fn save(
    db: &mut Connection,
    s: Scope,
    expected: Defaults,
    next: Defaults,
) -> Result<()> {
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    if read(&tx, s)? != expected {
        return Err(Error::Conflict);
    }
    let next = next.validate()?;
    if next != expected {
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS transfer_defaults(
            workspace INTEGER NOT NULL, environment INTEGER NOT NULL,
            payload TEXT NOT NULL, sha256 TEXT NOT NULL,
            PRIMARY KEY(workspace,environment)
        ) STRICT, WITHOUT ROWID;",
        )?;
        if next == Defaults::default() {
            tx.execute(
                "DELETE FROM transfer_defaults WHERE workspace=? AND environment=?",
                params![s.workspace, s.environment],
            )?;
        } else {
            let payload = serde_json::to_string(&next)?;
            tx.execute(
                "INSERT OR REPLACE INTO transfer_defaults VALUES(?,?,?,?)",
                params![s.workspace, s.environment, payload, hash(&payload)],
            )?;
        }
    }
    tx.commit()?;
    Ok(())
}

pub(super) fn destinations(db: &Connection, s: Scope) -> Result<Vec<Destination>> {
    let mut query = db.prepare(
        "SELECT rule,directory FROM paths
        WHERE workspace=? AND environment=? ORDER BY rule LIMIT 4097",
    )?;
    let mut rows = query.query(params![s.workspace, s.environment])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        if out.len() >= 4096 {
            return Err(Error::Invalid("目录记忆超过 4096 条，请先按规则核对"));
        }
        out.push(Destination {
            rule: serde_json::from_str(&row.get::<_, String>(0)?)?,
            directory: PathBuf::from(row.get::<_, String>(1)?),
        });
    }
    Ok(out)
}

pub(super) fn clear(db: &mut Connection, s: Scope, rows: &[Destination]) -> Result<()> {
    if rows.is_empty() || rows.len() > 4096 {
        return Err(Error::Invalid("请核对要移除的目录记忆"));
    }
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    for row in rows {
        let count = tx.execute(
            "DELETE FROM paths WHERE workspace=? AND environment=? AND rule=? AND directory=?",
            params![
                s.workspace,
                s.environment,
                serde_json::to_string(&row.rule)?,
                row.directory.to_str().ok_or(Error::Denied)?
            ],
        )?;
        if count != 1 {
            return Err(Error::Conflict);
        }
    }
    tx.commit()?;
    Ok(())
}
