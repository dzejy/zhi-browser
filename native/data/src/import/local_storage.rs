//! Reconstruct Chromium's committed Local Storage in memory. Opening the original
//! LevelDB, even just to iterate it, can create a LOCK or rewrite a manifest.
use super::{Error, Files, Result};
use rusty_leveldb::{DB, in_memory};
use serde_json::{Map, Value};
use std::path::Path;

const PREFIX: &str = "Local Storage/leveldb/";
const ALLOWED: &[&str] = &[
    "zhi-nav-links",
    "zhi-nav-engines",
    "zhi-nav-selected-engine",
    "zhi.ui.visualMode",
    "zhi.theme.current",
    "zhi-snow-mode",
    "zhi-snow-paused",
    "zhi-commands",
];

pub(super) fn is_db_file(name: &str) -> bool {
    fn digits(s: &str) -> bool {
        !s.is_empty() && s.len() <= 20 && s.bytes().all(|b| b.is_ascii_digit())
    }
    name == "CURRENT"
        || name.strip_prefix("MANIFEST-").is_some_and(digits)
        || name
            .split_once('.')
            .is_some_and(|(stem, ext)| digits(stem) && matches!(ext, "log" | "ldb" | "sst"))
}

fn from_bytes(data: &[u8]) -> Result<String> {
    if data.len() > 8 * 1024 * 1024 {
        return Err(Error::Invalid("旧版首页配置过大"));
    }
    match data.split_first() {
        Some((1, bytes)) => Ok(bytes.iter().map(|b| char::from(*b)).collect()),
        Some((0, bytes)) if bytes.len() % 2 == 0 => {
            let words = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .copied()
                .map(u16::from_le_bytes)
                .collect::<Vec<_>>();
            String::from_utf16(&words).map_err(|_| Error::Damaged)
        }
        _ => Err(Error::Damaged),
    }
}

fn load(files: &Files) -> Result<Value> {
    let Some(current) = files.get(&format!("{PREFIX}CURRENT")) else {
        if files.keys().any(|k| k.starts_with(PREFIX)) {
            return Err(Error::Damaged);
        }
        return Ok(Value::Null);
    };
    let manifest = std::str::from_utf8(current)
        .map_err(|_| Error::Damaged)?
        .strip_suffix('\n')
        .ok_or(Error::Damaged)?;
    if !manifest.starts_with("MANIFEST-")
        || !is_db_file(manifest)
        || !files.contains_key(&format!("{PREFIX}{manifest}"))
    {
        return Err(Error::Damaged);
    }
    let mut opt = in_memory();
    opt.paranoid_checks = true;
    opt.create_if_missing = false;
    let dir = Path::new("snapshot");
    for (key, data) in files {
        let Some(name) = key.strip_prefix(PREFIX) else {
            continue;
        };
        if !is_db_file(name) {
            return Err(Error::Damaged);
        }
        opt.env
            .open_writable_file(&dir.join(name))
            .map_err(|_| Error::Damaged)?
            .write_all(data)?;
    }
    let mut db = DB::open(dir, opt).map_err(|_| Error::Damaged)?;
    let at = db.get_snapshot();
    let version = db.get_at(&at, b"VERSION").map_err(|_| Error::Damaged)?;
    if version.as_deref() != Some(b"1") {
        return Err(Error::Future);
    }
    let mut out = Map::new();
    for &name in ALLOWED {
        let key = format!("_file://\0\x01{name}");
        if let Some(word) = db.get_at(&at, key.as_bytes()).map_err(|_| Error::Damaged)? {
            let text = from_bytes(&word)?;
            let value = match name {
                "zhi-nav-links" | "zhi-nav-engines" | "zhi-commands" => {
                    serde_json::from_str(&text)?
                }
                _ => Value::String(text),
            };
            out.insert(name.to_owned(), value);
        }
    }
    Ok(Value::Object(out))
}

pub(super) fn read(files: &Files) -> Result<Value> {
    // Legacy decoder failures are confined to this optional segment.
    std::panic::catch_unwind(|| load(files)).map_err(|_| Error::Damaged)?
}
