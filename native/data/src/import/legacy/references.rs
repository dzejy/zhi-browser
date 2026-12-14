//! Only the public UUID v4 fields of the 4.0 profile index are meaningful to
//! migration. Never invoke DPAPI on a legacy blob or add it to Files. The
//! hash of the whole file lives in the in-memory consistency check alone.
use super::{Error, Result};
use crate::model::hash;
use serde::Deserialize;
use std::{fs, io::Read, path::Path};
use zeroize::Zeroizing;

const LIMIT: u64 = 2 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope<'a> {
    version: u32,
    #[serde(borrow)]
    items: Vec<Entry<'a>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry<'a> {
    id: &'a str,
    sealed: &'a str,
}

fn uuid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            14 => b == b'4',
            19 => matches!(b, b'8' | b'9' | b'a' | b'b'),
            _ => b.is_ascii_hexdigit() && !b.is_ascii_uppercase(),
        })
}

fn references(bytes: &[u8]) -> Option<Vec<String>> {
    let index: Envelope<'_> =
        serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)).ok()?;
    if index.version != 1 || index.items.len() > 16 {
        return None;
    }
    let mut digests = Vec::new();
    for item in index.items {
        if !uuid(item.id) || item.sealed.is_empty() {
            return None;
        }
        let key = hash(format!("zhi-ai-reference-v1/{}", item.id).as_bytes());
        if digests.contains(&key) {
            return None;
        }
        digests.push(key);
    }
    Some(digests)
}

#[derive(Default)]
pub(super) struct Index {
    pub(super) present: bool,
    pub(super) seal: Option<String>,
    pub(super) references: Option<Vec<String>>,
}

pub(super) fn scan(root: &Path) -> Result<Index> {
    let path = root.join("browser-data/ai-profiles.json");
    match fs::symlink_metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Index::default()),
        Err(e) => return Err(e.into()),
        Ok(info) if !info.is_file() => return Err(Error::Denied),
        _ => (),
    }
    let f = crate::local_path::read_handle(&path)?;
    let len = f.metadata()?.len();
    let mut index = Index {
        present: true,
        ..Default::default()
    };
    // An oversized or damaged index must not prevent migration of unrelated
    // records. Never claim that any references from such an index are usable.
    if len > LIMIT {
        index.seal = Some("oversized".to_owned());
        return Ok(index);
    }
    let mut bytes = Zeroizing::new(Vec::with_capacity(len as usize));
    f.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != len {
        return Err(Error::Changed);
    }
    index.seal = Some(hash(&bytes));
    index.references = references(&bytes);
    Ok(index)
}
