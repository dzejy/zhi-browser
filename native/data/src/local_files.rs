//! The user grants access to one selected file for a single verification.
//! Never persist its directory or install a watcher. A new path is required to
//! verify a move, and opt-in text is stored only as an immutable excerpt.
use crate::{
    Error, Kind, Record, Result, Scope, Store, local_path,
    store::{lookup, revoke_marked, write_record},
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{io::Read, path::Path};

const MAX_FILE: u64 = 256 * 1024 * 1024;
const MAX_TEXT: u64 = 4 * 1024 * 1024;
pub const LOCAL_PAGE: usize = 24;
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct LocalPreview {
    pub scope: Scope,
    pub filename: String,
    pub sha256: String,
    pub bytes: u64,
    /// Page numbers for PDFs are user annotations. A zero denotes a whole file.
    pub page: u32,
    pub extract: bool,
    pub text_chars: usize,
    pub sample: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct LocalRecord {
    pub scope: Scope,
    pub id: u64,
    pub version: u64,
    pub filename: String,
    pub sha256: String,
    pub bytes: u64,
    pub page: u32,
    pub text_chars: usize,
    pub revisions: usize,
    pub citations: usize,
    pub copies: usize,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct LocalList {
    pub scope: Scope,
    pub offset: usize,
    pub total: usize,
    pub rows: Vec<LocalRecord>,
}

fn inspect(s: Scope, path: &Path, page: u32, extract: bool) -> Result<(LocalPreview, String)> {
    let filename = path
        .file_name()
        .and_then(|f| f.to_str())
        .ok_or(Error::Invalid("本地文件名"))?;
    if filename.len() > 1024 || filename.chars().any(char::is_control) || page > 1_000_000 {
        return Err(Error::Invalid("文件名或页码"));
    }
    let extension = path
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if extract
        && !matches!(
            extension.as_str(),
            "txt" | "md" | "csv" | "tsv" | "markdown"
        )
    {
        return Err(Error::Invalid(
            "当前仅可提取 UTF-8 的 TXT、Markdown、CSV 或 TSV，请改为只存引用",
        ));
    }
    if page > 0 && extension != "pdf" && !extract {
        return Err(Error::Invalid("只有 PDF 引用或分页文本支持页码"));
    }
    let mut file = local_path::read_handle(path)?;
    let md = file.metadata()?;
    let limit = if extract { MAX_TEXT } else { MAX_FILE };
    if md.len() > limit {
        return Err(Error::Invalid(if extract {
            "文本超过 4 MiB，可改为只存引用"
        } else {
            "单个文件超过 256 MiB"
        }));
    }
    let mut raw = Vec::new();
    let mut digest = Sha256::new();
    let mut buf = vec![0u8; 128 * 1024];
    let mut bytes = 0;
    let mut pdf_header = [0u8; 5];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        let start = (bytes as usize).min(pdf_header.len());
        let keep = n.min(pdf_header.len() - start);
        pdf_header[start..start + keep].copy_from_slice(&buf[..keep]);
        bytes += n as u64;
        if bytes > md.len() {
            return Err(Error::Changed);
        }
        digest.update(&buf[..n]);
        if extract {
            raw.extend_from_slice(&buf[..n]);
        }
    }
    if bytes != md.len() || md.modified().ok() != file.metadata()?.modified().ok() {
        return Err(Error::Changed);
    }
    if page > 0 && extension == "pdf" && &pdf_header != b"%PDF-" {
        return Err(Error::Invalid("PDF 文件头不匹配，请核对文件或取消页码"));
    }
    let mut text = String::new();
    if extract {
        let source = std::str::from_utf8(&raw)
            .map_err(|_| Error::Invalid("文字编码无法提取，请改为只存引用"))?;
        let source = source.strip_prefix('\u{feff}').unwrap_or(source);
        let slice = if page == 0 {
            source
        } else {
            source
                .split('\x0c')
                .nth(page as usize - 1)
                .ok_or(Error::Invalid("没有对应的分页文字"))?
        };
        if slice.trim().is_empty() || slice.contains('\0') {
            return Err(Error::Invalid("未发现可读取的正文，请改为只存引用"));
        }
        text = slice.to_owned();
    }
    Ok((
        LocalPreview {
            scope: s,
            filename: filename.to_owned(),
            sha256: format!("{:x}", digest.finalize()),
            bytes,
            page,
            extract,
            text_chars: text.chars().count(),
            sample: text.chars().take(240).collect(),
        },
        text,
    ))
}

impl LocalPreview {
    pub fn inspect(s: Scope, path: impl AsRef<Path>, page: u32, extract: bool) -> Result<Self> {
        Ok(inspect(s, path.as_ref(), page, extract)?.0)
    }
    fn verify(&self, s: Scope, path: &Path, approved: bool) -> Result<String> {
        if !approved || s != self.scope {
            return Err(Error::Denied);
        }
        let (actual, text) = inspect(s, path, self.page, self.extract)?;
        if actual != *self {
            return Err(Error::Changed);
        }
        Ok(text)
    }
    fn title(&self) -> String {
        if self.page == 0 {
            self.filename.clone()
        } else {
            format!("{} · 第 {} 页", self.filename, self.page)
        }
    }
}
fn get(db: &Connection, s: Scope, id: u64) -> Result<LocalRecord> {
    db.prepare_cached(
        "SELECT r.id,r.version,f.filename,f.sha256,f.bytes,f.page,length(r.body),
        (SELECT count(*) FROM revisions WHERE id=r.id),
        (SELECT count(*) FROM citations WHERE source=r.id),
        (SELECT count(*) FROM excerpt_origins WHERE source=r.id)
        FROM records r JOIN local_files f ON f.source=r.id
        WHERE r.id=? AND r.workspace=? AND r.environment=? AND r.kind=4 AND r.purging=0",
    )?
    .query_row(params![id, s.workspace, s.environment], |r| {
        Ok(LocalRecord {
            scope: s,
            id: r.get(0)?,
            version: r.get(1)?,
            filename: r.get(2)?,
            sha256: r.get(3)?,
            bytes: r.get(4)?,
            page: r.get(5)?,
            text_chars: r.get(6)?,
            revisions: r.get(7)?,
            citations: r.get(8)?,
            copies: r.get(9)?,
        })
    })
    .optional()?
    .ok_or(Error::Conflict)
}
fn attach(db: &Connection, id: u64, v: &LocalPreview) -> Result<LocalRecord> {
    db.execute(
        "INSERT INTO local_files(source,sha256,filename,bytes,page) VALUES(?,?,?,?,?)",
        params![id, v.sha256, v.filename, v.bytes, v.page],
    )?;
    get(db, v.scope, id)
}

impl Store {
    pub fn local_files(&self, s: Scope, offset: usize) -> Result<LocalList> {
        let tx = self.db.unchecked_transaction()?;
        let base = " FROM records r JOIN local_files f ON f.source=r.id WHERE r.workspace=? AND r.environment=? AND r.purging=0";
        let total = tx.query_row(
            &format!("SELECT count(*){base}"),
            params![s.workspace, s.environment],
            |r| r.get::<_, usize>(0),
        )?;
        let offset = offset.min(total.saturating_sub(1)) / LOCAL_PAGE * LOCAL_PAGE;
        let ids = tx
            .prepare(&format!(
                "SELECT r.id{base} ORDER BY r.updated_ms DESC,r.id DESC LIMIT ? OFFSET ?"
            ))?
            .query_map(
                params![s.workspace, s.environment, LOCAL_PAGE, offset],
                |r| r.get::<_, u64>(0),
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let rows = ids
            .into_iter()
            .map(|id| get(&tx, s, id))
            .collect::<Result<Vec<_>>>()?;
        tx.commit()?;
        Ok(LocalList {
            scope: s,
            offset,
            total,
            rows,
        })
    }

    pub fn import_local(
        &mut self,
        s: Scope,
        path: impl AsRef<Path>,
        v: &LocalPreview,
        approved: bool,
    ) -> Result<LocalRecord> {
        let text = v.verify(s, path.as_ref(), approved)?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let duplicate=tx.query_row("SELECT EXISTS(SELECT 1 FROM records r JOIN local_files f ON f.source=r.id
            WHERE r.workspace=? AND r.environment=? AND r.purging=0 AND f.sha256=? AND f.page=? AND (length(r.body)>0)=?)",
            params![s.workspace,s.environment,v.sha256,v.page,v.extract],|r|r.get::<_,bool>(0))?;
        if duplicate {
            return Err(Error::Invalid("相同版本已保存，可核对已有文件引用"));
        }
        let anchor =
            serde_json::json!({"type":"local","sha256":v.sha256,"bytes":v.bytes,"page":v.page});
        let row = write_record(
            &tx,
            &Record {
                scope: s,
                kind: Kind::Excerpt,
                folder: "本地文件".into(),
                title: v.title(),
                anchor: anchor.to_string(),
                body: text,
                ..Default::default()
            },
            None,
        )?;
        let result = attach(&tx, row.id, v)?;
        tx.commit()?;
        Ok(result)
    }

    /// The path itself never survives approval. Keep the verified file name for
    /// future user identification, together with the original digest and page.
    pub fn relink_local(
        &mut self,
        s: Scope,
        expected: &LocalRecord,
        path: impl AsRef<Path>,
        v: &LocalPreview,
        approved: bool,
    ) -> Result<LocalRecord> {
        if s != expected.scope
            || expected.sha256 != v.sha256
            || expected.bytes != v.bytes
            || v.page != expected.page
            || v.extract != (expected.text_chars > 0)
        {
            return Err(Error::Changed);
        }
        let text = v.verify(s, path.as_ref(), approved)?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if get(&tx, s, expected.id)? != *expected {
            return Err(Error::Changed);
        }
        let mut row = lookup(&tx, s, expected.id)?.ok_or(Error::Conflict)?;
        if row.body != text {
            return Err(Error::Changed);
        }
        if expected.filename == v.filename {
            return Ok(expected.clone());
        }
        tx.execute("DELETE FROM local_files WHERE source=?", [row.id])?;
        row.title = v.title();
        let updated = write_record(&tx, &row, None)?;
        let result = attach(&tx, updated.id, v)?;
        tx.commit()?;
        Ok(result)
    }

    /// This removes derived text, its search index, versions and attachment
    /// metadata. Explicitly shared excerpts remain independently owned.
    pub fn revoke_local(&mut self, s: Scope, expected: &LocalRecord) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if get(&tx, s, expected.id)? != *expected {
            return Err(Error::Changed);
        }
        if tx.execute("UPDATE records SET purging=1 WHERE id=? AND version=? AND workspace=? AND environment=? AND purging=0",
            params![expected.id,expected.version,s.workspace,s.environment])?!=1 {
            return Err(Error::Conflict);
        }
        revoke_marked(&tx)?;
        tx.commit()?;
        let _ = self.finish_cleanup();
        Ok(())
    }
}
