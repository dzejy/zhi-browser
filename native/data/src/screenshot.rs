//! Explicitly attached, already-redacted PNGs. The blob is absent from Record,
//! FTS, revision JSON, citations, text exports and Agent material.
use crate::store::write_record;
use crate::{Error, Kind, Record, Result, Scope, Store, model::hash};
use flate2::{Crc, Decompress, FlushDecompress, Status};
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use std::{fs, io::Write, path::Path};

const MAX_BYTES: usize = 32 * 1024 * 1024;
const MAX_PIXELS: u64 = 32_000_000;
const SCHEMA: &str = "
    CREATE TABLE screenshots(
        record INTEGER PRIMARY KEY REFERENCES records(id) ON DELETE CASCADE,
        added_version INTEGER NOT NULL CHECK(added_version>0),
        width INTEGER NOT NULL CHECK(width BETWEEN 1 AND 32767),
        height INTEGER NOT NULL CHECK(height BETWEEN 1 AND 32767 AND width*height<=32000000),
        sha256 TEXT NOT NULL CHECK(length(sha256)=64),
        encoded BLOB NOT NULL CHECK(length(encoded) BETWEEN 57 AND 33554432)
    ) STRICT;
    PRAGMA user_version=4;";
const FILTER: &str = " FROM screenshots a JOIN records r ON r.id=a.record
    WHERE r.workspace=? AND r.environment=? AND r.id=? AND r.version=?
    AND r.purging=0 AND a.added_version<=r.version AND r.kind IN (3,7)";

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ScreenshotInfo {
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    pub sha256: String,
}

fn valid_dimensions(w: u32, h: u32) -> bool {
    (1..=32_767).contains(&w)
        && (1..=32_767).contains(&h)
        && u64::from(w) * u64::from(h) <= MAX_PIXELS
}

fn png_error() -> Error {
    Error::Invalid("截图需为已打码并重新编码的 RGBA8 PNG，最大 32 MiB、3200 万像素，单边 32767")
}

fn number(value: &[u8]) -> Result<u32> {
    Ok(u32::from_be_bytes(
        value.try_into().map_err(|_| png_error())?,
    ))
}

// Check the zlib stream and every scanline, without materializing a second
// image-sized buffer. Reject extra streams, truncated payloads and bombs.
struct Scan {
    decoder: Decompress,
    stride: usize,
    total: u64,
    finished: bool,
}

impl Scan {
    fn feed(&mut self, mut input: &[u8], last: bool) -> Result<()> {
        let flush = if last {
            FlushDecompress::Finish
        } else {
            FlushDecompress::None
        };
        let mut buffer = [0u8; 16_384];
        while !self.finished && (last || !input.is_empty()) {
            let before_in = self.decoder.total_in();
            let before_out = self.decoder.total_out();
            let status = self
                .decoder
                .decompress(input, &mut buffer, flush)
                .map_err(|_| png_error())?;
            let consumed = (self.decoder.total_in() - before_in) as usize;
            let produced = (self.decoder.total_out() - before_out) as usize;
            self.finished = status == Status::StreamEnd;
            if self.decoder.total_out() > self.total
                || (!self.finished && consumed == 0 && produced == 0)
            {
                return Err(png_error());
            }
            let offset = (self.stride - before_out as usize % self.stride) % self.stride;
            if (offset..produced)
                .step_by(self.stride)
                .any(|i| buffer[i] > 4)
            {
                return Err(png_error());
            }
            input = &input[consumed..];
        }
        if !input.is_empty() || (last && self.decoder.total_out() != self.total) {
            return Err(png_error());
        }
        Ok(())
    }
}

fn inspect(data: &[u8]) -> Result<ScreenshotInfo> {
    if !(57..=MAX_BYTES).contains(&data.len()) || !data.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(png_error());
    }
    let mut tail = &data[8..];
    let mut dimensions = None;
    let mut stream: Option<Scan> = None;
    let mut metadata = 0u8;
    for _ in 0..65_536 {
        if tail.len() < 12 {
            return Err(png_error());
        }
        let n = number(&tail[..4])? as usize;
        if n > tail.len() - 12 {
            return Err(png_error());
        }
        let key = &tail[4..8];
        let payload = &tail[8..n + 8];
        let mut crc = Crc::new();
        crc.update(&tail[4..n + 8]);
        if crc.sum() != number(&tail[n + 8..n + 12])? {
            return Err(png_error());
        }
        tail = &tail[n + 12..];
        match key {
            b"IHDR" if dimensions.is_none() && n == 13 && payload[8..] == [8, 6, 0, 0, 0] => {
                let (width, height) = (number(&payload[..4])?, number(&payload[4..8])?);
                if !valid_dimensions(width, height) {
                    return Err(png_error());
                }
                dimensions = Some((width, height));
            }
            b"IDAT" => {
                let (width, height) = dimensions.ok_or_else(png_error)?;
                let stride = width as usize * 4 + 1;
                stream
                    .get_or_insert_with(|| Scan {
                        decoder: Decompress::new(true),
                        stride,
                        total: stride as u64 * u64::from(height),
                        finished: false,
                    })
                    .feed(payload, false)?;
            }
            b"IEND" if n == 0 && tail.is_empty() => {
                let (width, height) = dimensions.ok_or_else(png_error)?;
                stream.as_mut().ok_or_else(png_error)?.feed(&[], true)?;
                return Ok(ScreenshotInfo {
                    width,
                    height,
                    bytes: data.len() as u64,
                    sha256: hash(data),
                });
            }
            // No private EXIF, textual comments, palettes, embedded profiles,
            // animation, interlacing or user-supplied opaque metadata.
            _ if dimensions.is_some() && stream.is_none() => {
                let flag = match key {
                    b"sRGB" if n == 1 && payload[0] <= 3 => 1,
                    b"gAMA" if n == 4 => 2,
                    b"pHYs" if n == 9 => 4,
                    b"cHRM" if n == 32 => 8,
                    _ => return Err(png_error()),
                };
                if metadata & flag != 0 {
                    return Err(png_error());
                }
                metadata |= flag;
            }
            _ => return Err(png_error()),
        }
    }
    Err(png_error())
}

fn schema(db: &Connection) -> Result<i64> {
    Ok(db.query_row("PRAGMA user_version", [], |r| r.get(0))?)
}

pub(crate) fn size(db: &Connection, scope: Scope, host: &str) -> Result<u64> {
    if schema(db)? < 4 {
        return Ok(0);
    }
    Ok(db.query_row(
        "SELECT coalesce(sum(length(a.encoded)),0) FROM screenshots a JOIN records r ON r.id=a.record
         WHERE r.workspace=? AND r.environment=? AND r.purging=0 AND (?='' OR rtrim(r.host,'.')=?)",
        params![scope.workspace, scope.environment, host, host],
        |r|r.get(0),
    )?)
}

fn read_info(r: &Row<'_>) -> rusqlite::Result<ScreenshotInfo> {
    Ok(ScreenshotInfo {
        width: r.get(0)?,
        height: r.get(1)?,
        bytes: r.get(2)?,
        sha256: r.get(3)?,
    })
}

pub(crate) fn info(
    db: &Connection,
    scope: Scope,
    id: u64,
    version: u64,
) -> Result<Option<ScreenshotInfo>> {
    if schema(db)? < 4 {
        return Ok(None);
    }
    let value = db
        .prepare_cached(&format!(
            "SELECT a.width,a.height,length(a.encoded),a.sha256{FILTER}"
        ))?
        .query_row(
            params![scope.workspace, scope.environment, id, version],
            read_info,
        )
        .optional()?;
    if let Some(s) = &value
        && (!valid_dimensions(s.width, s.height)
            || !(57..=MAX_BYTES as u64).contains(&s.bytes)
            || s.sha256.len() != 64
            || !s.sha256.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err(Error::Damaged);
    }
    Ok(value)
}

fn verified<'a>(row: &'a Row<'_>) -> Result<&'a [u8]> {
    let meta = read_info(row)?;
    let data = row.get_ref(4)?.as_blob().map_err(|_| Error::Damaged)?;
    if inspect(data).map_err(|_| Error::Damaged)? != meta {
        return Err(Error::Damaged);
    }
    Ok(data)
}

pub(crate) fn verify_all(db: &Connection) -> Result<()> {
    if schema(db)? >= 4 {
        let mut statement = db.prepare(
            "SELECT a.width,a.height,length(a.encoded),a.sha256,a.encoded,
                (r.kind IN (3,7) AND a.added_version<=r.version AND r.purging=0)
             FROM screenshots a LEFT JOIN records r ON r.id=a.record",
        )?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            if !row.get::<_, bool>(5)? {
                return Err(Error::Damaged);
            }
            verified(row)?;
        }
    }
    Ok(())
}

pub(crate) fn summary(db: &Connection) -> Result<Vec<(Scope, usize, u64)>> {
    if schema(db)? < 4 {
        return Ok(Vec::new());
    }
    Ok(db
        .prepare(
            "SELECT r.workspace,r.environment,count(*),sum(length(a.encoded))
         FROM screenshots a JOIN records r ON r.id=a.record WHERE r.purging=0
         GROUP BY r.workspace,r.environment ORDER BY r.workspace,r.environment",
        )?
        .query_map([], |r| {
            Ok((
                Scope {
                    workspace: r.get(0)?,
                    environment: r.get(1)?,
                },
                r.get(2)?,
                r.get(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}

pub(crate) fn extract(
    db: &Connection,
    scope: Scope,
    count: usize,
    bytes: u64,
    dest: &Path,
) -> Result<usize> {
    let _lease = crate::local_path::pin_parent(dest)?;
    let parent = crate::local_path::output(dest)?;
    if count == 0 || !parent.is_dir() {
        return Err(Error::Invalid("请选择截图导出目录"));
    }
    // Only the just-created private staging folder is eligible for cleanup.
    // All final names derive solely from numeric database IDs and versions.
    let stage = tempfile::Builder::new()
        .prefix(".zhi-images-")
        .tempdir_in(parent)?;
    let mut stmt = db.prepare(
        "SELECT a.width,a.height,length(a.encoded),a.sha256,a.encoded,r.id,r.version
         FROM screenshots a JOIN records r ON r.id=a.record
         WHERE r.workspace=? AND r.environment=? AND r.purging=0 ORDER BY r.id",
    )?;
    let mut rows = stmt.query(params![scope.workspace, scope.environment])?;
    let (mut exported, mut total) = (0usize, 0u64);
    while let Some(row) = rows.next()? {
        let data = verified(row)?;
        let id: u64 = row.get(5)?;
        let version: u64 = row.get(6)?;
        let path = stage.path().join(format!("note-{id}-v{version}.png"));
        crate::local_path::output(&path)?;
        let mut out = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        out.write_all(data)?;
        out.sync_all()?;
        drop(out);
        let stored = crate::local_path::read_handle(&path)?;
        if stored.metadata()?.len() != data.len() as u64 {
            return Err(Error::Damaged);
        }
        let mut hasher = sha2::Sha256::default();
        std::io::copy(
            &mut std::io::Read::take(stored, data.len() as u64 + 1),
            &mut hasher,
        )?;
        if format!("{:x}", sha2::Digest::finalize(hasher)) != row.get::<_, String>(3)? {
            return Err(Error::Damaged);
        }
        exported += 1;
        total += data.len() as u64;
    }
    if exported != count || total != bytes {
        return Err(Error::Changed);
    }
    crate::local_path::output(dest)?;
    fs::rename(stage.path(), dest)?;
    let _ = stage.keep();
    Ok(exported)
}

pub(crate) fn ensure_schema(tx: &Connection) -> Result<()> {
    match schema(tx)? {
        2 => {
            crate::history::install_rules(tx)?;
            tx.execute_batch(SCHEMA)?;
        }
        3 => tx.execute_batch(SCHEMA)?,
        4 | 5 => {}
        _ => return Err(Error::Future),
    }
    Ok(())
}

pub(crate) fn attach(
    tx: &Connection,
    row: &Record,
    png: &[u8],
    screenshot: &ScreenshotInfo,
) -> Result<()> {
    if !matches!(row.kind, Kind::Note | Kind::Snapshot)
        || screenshot.bytes != png.len() as u64
        || hash(png) != screenshot.sha256
    {
        return Err(Error::Damaged);
    }
    ensure_schema(tx)?;
    if tx.execute(
        "INSERT INTO screenshots(record,added_version,width,height,sha256,encoded)
         VALUES(?,?,?,?,?,?) ON CONFLICT(record) DO NOTHING",
        params![
            row.id,
            row.version,
            screenshot.width,
            screenshot.height,
            screenshot.sha256,
            png
        ],
    )? != 1
    {
        return Err(Error::Conflict);
    }
    let used: u64 = tx.query_row(
        "SELECT page_count*page_size FROM pragma_page_count,pragma_page_size",
        [],
        |r| r.get(0),
    )?;
    if used > crate::backup::MAX_DB {
        return Err(Error::Invalid(
            "截图将使资料库超过当前 128 MiB 整库备份上限，请改为另存图片",
        ));
    }
    Ok(())
}

impl Store {
    /// Save the text and its single redacted screenshot as one atomic change.
    /// An existing image is never silently replaced. Normal text edits preserve it.
    pub fn save_screenshot(&mut self, req: &Record, png: &[u8]) -> Result<Record> {
        if !matches!(req.kind, Kind::Note | Kind::Snapshot) || req.private || req.excluded {
            return Err(Error::Denied);
        }
        let screenshot = inspect(png)?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let row = write_record(&tx, req, None)?;
        attach(&tx, &row, png, &screenshot)?;
        tx.commit()?;
        Ok(row)
    }

    pub fn screenshot_info(
        &self,
        scope: Scope,
        id: u64,
        version: u64,
    ) -> Result<Option<ScreenshotInfo>> {
        info(&self.db, scope, id, version)
    }

    pub fn screenshot(&self, scope: Scope, id: u64, version: u64) -> Result<Option<Vec<u8>>> {
        if schema(&self.db)? < 4 {
            return Ok(None);
        }
        let mut stmt = self.db.prepare_cached(&format!(
            "SELECT a.width,a.height,length(a.encoded),a.sha256,a.encoded{FILTER}"
        ))?;
        let mut rows = stmt.query(params![scope.workspace, scope.environment, id, version])?;
        rows.next()?
            .map(|r| verified(r).map(<[u8]>::to_vec))
            .transpose()
    }
}
