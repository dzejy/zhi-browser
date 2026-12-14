//! 4.0 rebuilds chunk paths from a validated id and zero-based index.
//! Never use savePath, tempPath, referer, cookies or validators from old JSON.
use super::{ImportPlan, LIMIT};
use crate::{Error, Result, local_path};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{io::Read, path::Path};

const MAX_PARTS: usize = 4096;

/// One-off inspection of a caller-selected local copy. A length match
/// without an independently supplied digest is never proof of integrity.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct LegacyFileCheck {
    pub scope: crate::Scope,
    pub filename: String,
    pub filename_changed: bool,
    pub bytes: u64,
    pub sha256: String,
    pub size_matches: Option<bool>,
    pub digest_matches: Option<bool>,
    pub inconsistent: bool,
}

impl ImportPlan {
    /// Positive values are the total and received byte counts in 4.0.
    /// Missing and unreliable values are represented as zero.
    pub fn completed_sizes(&self, index: usize) -> Option<(u64, u64)> {
        self.completed.get(&index).copied()
    }

    pub fn check_completed_file(
        &self,
        scope: crate::Scope,
        index: usize,
        selection: &Path,
        digest: Option<&str>,
    ) -> Result<LegacyFileCheck> {
        let (total, received) = self.completed_sizes(index).ok_or(Error::Denied)?;
        let source = self.records.get(index).ok_or(Error::Denied)?;
        if digest.is_some_and(|s| s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit())) {
            return Err(Error::Invalid("SHA-256 应为 64 位十六进制"));
        }
        self.verify()?;
        let file = crate::LocalPreview::inspect(scope, selection, 0, false)?;
        self.verify()?;
        let size = if total == 0 { received } else { total };
        Ok(LegacyFileCheck {
            scope,
            filename_changed: !file.filename.eq_ignore_ascii_case(&source.title),
            filename: file.filename,
            bytes: file.bytes,
            size_matches: (size > 0).then_some(size == file.bytes),
            digest_matches: digest.map(|expected| file.sha256.eq_ignore_ascii_case(expected)),
            sha256: file.sha256,
            inconsistent: total != 0 && received != 0 && total != received,
        })
    }
}
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
pub enum PartStatus {
    Missing,
    Unavailable,
    OverLimit,
    WrongLength,
    Partial,
    Checked,
}
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct LegacyPart {
    pub record: usize,
    pub index: usize,
    pub expected: Option<u64>,
    pub bytes: Option<u64>,
    pub sha256: Option<String>,
    pub status: PartStatus,
}
pub(super) struct Source {
    record: usize,
    id: String,
    index: usize,
    expected: Option<u64>,
}
fn valid_id(id: &str) -> bool {
    let Some((stamp, key)) = id.strip_prefix("dl_").and_then(|v| v.split_once('_')) else {
        return false;
    };
    id.len() <= 120
        && !stamp.is_empty()
        && !key.is_empty()
        && stamp.bytes().all(|b| b.is_ascii_digit())
        && key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}
pub(super) fn collect(p: &mut ImportPlan, record: usize, v: &Value) -> Result<()> {
    if !matches!(
        v["status"].as_str(),
        Some("paused" | "pending" | "downloading" | "merging" | "error")
    ) {
        return Ok(());
    }
    let Some(id) = v["id"].as_str().filter(|id| valid_id(id)) else {
        p.warn("旧任务编号不符合 4.0 格式，未访问分片");
        return Ok(());
    };
    let Some(total) = v["totalSize"]
        .as_u64()
        .filter(|v| *v <= 9_007_199_254_740_991)
    else {
        p.warn("旧下载大小无效，未访问分片");
        return Ok(());
    };
    let threads = v["threads"]
        .as_u64()
        .filter(|n| v["supportsRange"] == true && (2..=32).contains(n))
        .unwrap_or(1);
    let count = threads.min(total.max(1));
    let width = total.div_ceil(count);
    for n in 0..count {
        if n > 0 && n * width >= total {
            break;
        }
        if p.part_sources.len() >= MAX_PARTS {
            return Err(Error::Invalid("旧版待检查分片超过 4096 个"));
        }
        p.part_sources.push(Source {
            record,
            id: id.to_owned(),
            index: n as usize,
            expected: (total > 0).then_some((total - n * width).min(width)),
        });
    }
    Ok(())
}
fn check(path: &Path, part: &mut LegacyPart, budget: &mut u64) -> Result<()> {
    local_path::check(path)?;
    let meta = match path.symlink_metadata() {
        Ok(md) => md,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            part.status = PartStatus::Missing;
            return Ok(());
        }
        Err(e) => return Err(e.into()),
    };
    if !meta.is_file() {
        return Err(Error::Denied);
    }
    let bytes = meta.len();
    part.bytes = Some(bytes);
    if bytes > *budget {
        part.status = PartStatus::OverLimit;
        return Ok(());
    }
    *budget -= bytes;
    let mut file = local_path::read_handle(path)?;
    let mut buffer = vec![0; 64 * 1024];
    let mut read = 0u64;
    let mut digest = Sha256::new();
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        read += n as u64;
        if read > bytes {
            return Err(Error::Changed);
        }
        digest.update(&buffer[..n]);
    }
    if bytes != read || meta.modified().ok() != file.metadata()?.modified().ok() {
        return Err(Error::Changed);
    }
    part.sha256 = Some(format!("{:x}", digest.finalize()));
    part.status = match part.expected {
        Some(len) if bytes > len => PartStatus::WrongLength,
        Some(len) if bytes == len => PartStatus::Checked,
        _ => PartStatus::Partial,
    };
    Ok(())
}
pub(super) fn inventory(p: &ImportPlan) -> Result<Vec<LegacyPart>> {
    let mut budget = LIMIT.saturating_sub(p.manifest.iter().map(|f| f.bytes).sum());
    let mut parts = Vec::new();
    for item in &p.part_sources {
        let path = p
            .source
            .join("download_temp")
            .join(&item.id)
            .join(format!("chunk_{}.tmp", item.index));
        let mut part = LegacyPart {
            record: item.record,
            index: item.index,
            expected: item.expected,
            bytes: None,
            sha256: None,
            status: PartStatus::Unavailable,
        };
        if let Err(Error::Changed) = check(&path, &mut part, &mut budget) {
            return Err(Error::Changed);
        }
        parts.push(part);
    }
    Ok(parts)
}
