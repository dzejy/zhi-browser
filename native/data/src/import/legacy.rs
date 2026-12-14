//! 4.0's store had a root and a second browser-data/ directory. Paths in those
//! files are data, never instructions to open another file or execute a command.
mod history;
mod layout;
mod references;

use super::{Error, Files, ImportPlan, Kind, Record, Result};
use crate::safe_link;
pub use layout::{
    LegacyCommand, LegacyGroup, LegacyLayout, LegacyLink, LegacyTab, LegacyWorkspace,
};
use serde_json::Value;

fn string(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}
fn integer(v: &Value, key: &str) -> i64 {
    v.get(key).and_then(Value::as_i64).unwrap_or_default()
}
fn flag(v: &Value, key: &str) -> bool {
    v.get(key).and_then(Value::as_bool).unwrap_or_default()
}
fn hidden(v: &Value) -> bool {
    [
        "private",
        "isPrivate",
        "incognito",
        "isIncognito",
        "temporary",
        "excluded",
    ]
    .iter()
    .any(|k| v.get(k).is_some_and(|x| x != false && !x.is_null()))
}
fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn read(files: &Files, name: &str) -> Result<Value> {
    match files.get(name) {
        Some(bytes) => Ok(serde_json::from_slice(
            bytes.strip_prefix(&[239, 187, 191]).unwrap_or(bytes),
        )?),
        None => Ok(Value::Null),
    }
}
fn checked(files: &Files, name: &str, p: &mut ImportPlan) -> Value {
    match read(files, name) {
        Ok(value) if !value.is_null() || !files.contains_key(name) => value,
        _ => {
            p.skip(format!("{name} 解析失败，该项保留原件"));
            Value::Null
        }
    }
}
fn import_list(p: &mut ImportPlan, files: &Files, name: &str, kind: Kind) -> Result<()> {
    if !files.contains_key(name) {
        return Ok(());
    }
    let data = checked(files, name, p);
    if !data.is_array() {
        if !data.is_null() {
            p.skip(format!("{name} 结构未知"))
        }
        return Ok(());
    }
    for (i, v) in list(&data).iter().enumerate() {
        if !v.is_object() || hidden(v) {
            p.skip(format!("{name} 第 {} 条无效或属于临时资料", i + 1));
            continue;
        }
        let id = string(v, "id");
        let mut complete = None;
        let mut row = Record {
            kind,
            title: string(v, "title"),
            url: string(v, "url"),
            created_ms: integer(v, "createdAt"),
            updated_ms: integer(v, "updatedAt"),
            ..Record::default()
        };
        match kind {
            Kind::Note => {
                if !v["content"].is_string() || id.is_empty() {
                    p.skip(format!("{name} 第 {} 条缺少笔记编号或内容", i + 1));
                    continue;
                }
                row.body = string(v, "content");
                row.created_ms = row.updated_ms;
                row.url.clear();
            }
            Kind::History => {
                row.created_ms = integer(v, "visitedAt");
                row.updated_ms = row.created_ms;
            }
            Kind::Bookmark => row.folder = string(v, "folder"),
            Kind::Download => {
                row.title = string(v, "filename");
                if row.title.is_empty() || row.title.contains(['/', '\\', ':']) || id.is_empty() {
                    p.skip(format!("{name} 第 {} 条无效", i + 1));
                    continue;
                }
                if row.created_ms == 0 {
                    row.created_ms = integer(v, "startedAt")
                }
                let state = if v.get("status").is_some() {
                    string(v, "status")
                } else {
                    string(v, "state")
                };
                let received = integer(v, "downloadedSize").max(integer(v, "receivedBytes"));
                let total = integer(v, "totalSize").max(integer(v, "totalBytes"));
                row.body = match state.as_str() {
                    "completed" | "done" | "complete" => {
                        let count = |v: i64| {
                            if (1..=9_007_199_254_740_991).contains(&v) {
                                v as u64
                            } else {
                                0
                            }
                        };
                        complete = Some((count(total), count(received)));
                        format!("旧版已完成 · {received}/{total} B · 未验证文件")
                    }
                    "cancelled" | "canceled" => "旧版已取消".to_owned(),
                    _ => {
                        p.warn(format!(
                            "{name} 第 {} 条分片归 4.0 管理，5.0 不能接管原文件",
                            i + 1
                        ));
                        format!("旧版未完成 · {received}/{total} B · 原进度保留在旧版")
                    }
                };
                // A signed URL stripped of its query is not the original download.
                if safe_link(&row.url).is_err() || safe_link(&row.url)? != row.url {
                    row.url.clear();
                    p.warn("部分下载链接需要重新授权，已省略");
                }
            }
            _ => return Err(Error::Invalid("旧版类型")),
        }
        let key = if id.is_empty() { &row.url } else { &id };
        let record = p.records.len();
        p.add(&format!("{name}/{key}"), row)?;
        if let Some(size) = complete
            && p.records.len() > record
        {
            p.completed.insert(record, size);
        }
        if name == "downloads.json" && kind == Kind::Download && p.records.len() > record {
            super::parts::collect(p, record, v)?;
        }
    }
    Ok(())
}

pub(super) fn account_seal(source: &std::path::Path) -> Result<Option<String>> {
    Ok(references::scan(source)?.seal)
}

pub(super) fn parse(p: &mut ImportPlan, files: &Files) -> Result<()> {
    let accounts = references::scan(&p.source)?;
    if files.keys().all(|s| s.starts_with("Local Storage/")) && !accounts.present {
        return Err(Error::Invalid(
            "找不到智浏览器 4.0 资料。请选择含 browser-data 的旧版副本",
        ));
    }
    import_list(p, files, "browser-data/bookmarks.json", Kind::Bookmark)?;
    import_list(p, files, "quick-notes.json", Kind::Note)?;
    let mut prefs = layout::preview(p, files)?;
    p.account_seal = accounts.seal;
    prefs.has_sealed_profiles = accounts.present;
    prefs.needs_authorization |= accounts.present;
    prefs.account_refs = accounts.references;
    if accounts.present {
        p.warn(if prefs.account_refs.is_some() {
            "仅核对旧版 AI 配置引用，不解密或迁移受保护内容。请在新环境重新授权"
        } else {
            "检测到旧版 AI 配置，索引格式异常或过大。不导入账号，原件保留，请重新授权"
        });
    }
    p.legacy = Some(prefs);
    import_list(p, files, "browser-data/downloads.json", Kind::Download)?;
    import_list(p, files, "downloads.json", Kind::Download)?;
    history::add(p, files)?;
    Ok(())
}
