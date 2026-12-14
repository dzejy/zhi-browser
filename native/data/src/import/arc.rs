use super::{Error, ImportPlan, Kind, Record, Result};
use crate::safe_link;
use serde::Serialize;

/// Names and order come from the file. Never infer an absent category or a login.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ArcEntry {
    pub record: usize,
    pub line: usize,
    /// Original heading positions distinguish equally named spaces/sections.
    /// Zero means the file did not identify a heading at that level.
    pub space_line: usize,
    pub section_line: usize,
    pub space: String,
    pub section: String,
    pub folders: Vec<String>,
}

fn group(text: &str) -> bool {
    matches!(
        text.to_ascii_lowercase().as_str(),
        "favorites"
            | "favourites"
            | "pinned tabs"
            | "other tabs"
            | "regular tabs"
            | "tabs"
            | "today tabs"
            | "unpinned tabs"
            | "pinned"
            | "folders"
            | "收藏夹"
            | "收藏"
            | "固定标签"
            | "已固定的标签页"
            | "普通标签"
            | "其他标签页"
            | "文件夹"
    )
}

fn describe(
    line: usize,
    record: usize,
    headers: &[(usize, String, usize)],
    folders: &[(usize, String, usize)],
) -> ArcEntry {
    let mut meta = ArcEntry {
        record,
        line,
        ..Default::default()
    };
    for (i, (_, label, source_line)) in headers.iter().enumerate() {
        if group(label) && meta.section.is_empty() {
            meta.section = label.clone();
            meta.section_line = *source_line;
        } else if i == 0 {
            meta.space = label.clone();
            meta.space_line = *source_line;
        } else {
            meta.folders.push(label.clone())
        }
    }
    for (_, label, source_line) in folders {
        if group(label) && meta.section.is_empty() && meta.folders.is_empty() {
            meta.section = label.clone();
            meta.section_line = *source_line;
        } else {
            meta.folders.push(label.clone())
        }
    }
    meta
}

fn title(text: &str) -> String {
    text.trim()
        .trim_matches(['*', '_'])
        .trim()
        .trim_end_matches([':', '：'])
        .trim()
        .to_owned()
}

fn link(text: &str) -> Option<(&str, &str)> {
    if text.starts_with('!') {
        return None;
    }
    if let Some((name, rest)) = text.strip_prefix('[').and_then(|s| s.split_once("](")) {
        let target = rest.strip_suffix(')')?.trim();
        let target = if let Some(value) = target.strip_prefix('<') {
            value.strip_suffix('>')?
        } else {
            let mut level = 0usize;
            for ch in target.chars() {
                match ch {
                    '(' => level += 1,
                    ')' => level = level.checked_sub(1)?,
                    _ => {}
                }
            }
            if level != 0 {
                return None;
            }
            target
        };
        if target.chars().any(char::is_whitespace) || target.contains(['<', '>', '"']) {
            return None;
        }
        return Some((name, target));
    }
    let target = text
        .strip_prefix('<')
        .and_then(|s| s.strip_suffix('>'))
        .unwrap_or(text);
    if (target.starts_with("https://") || target.starts_with("http://"))
        && !target.chars().any(char::is_whitespace)
    {
        return Some(("", target.trim()));
    }
    None
}

pub(super) fn parse(p: &mut ImportPlan, bytes: &[u8]) -> Result<()> {
    let text = std::str::from_utf8(bytes).map_err(|_| Error::Invalid("Arc 导出需为 UTF-8"))?;
    let mut headers: Vec<(usize, String, usize)> = Vec::new();
    let mut folders: Vec<(usize, String, usize)> = Vec::new();
    let mut fence: Option<(u8, usize)> = None;
    let mut comment = false;
    for (index, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        if p.skipped >= super::MAX_ROWS {
            return Err(Error::Invalid("Arc 失败清单达到十万项，请按空间拆分后重试"));
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if comment {
            if trimmed.contains("-->") {
                comment = false;
            }
            continue;
        }
        if fence.is_none() && trimmed.starts_with("<!--") {
            comment = !trimmed.contains("-->");
            continue;
        }
        let marker = trimmed.as_bytes()[0];
        let width = trimmed.bytes().take_while(|c| *c == marker).count();
        if matches!(marker, b'~' | b'`') && width >= 3 {
            if let Some((open, required)) = fence {
                if marker == open && width >= required && trimmed[width..].trim().is_empty() {
                    fence = None;
                }
            } else {
                fence = Some((marker, width));
            }
            continue;
        }
        if fence.is_some() {
            continue;
        }
        if line.len() > 40_960 {
            p.skip(format!("第 {} 行过长", index + 1));
            continue;
        }
        let depth = trimmed.bytes().take_while(|c| *c == b'#').count();
        if (1..=6).contains(&depth) && trimmed[depth..].starts_with(' ') {
            headers.retain(|(d, _, _)| *d < depth);
            folders.clear();
            let name = title(&trimmed[depth..]);
            if !name.eq_ignore_ascii_case("Arc Data Export")
                && !name.is_empty()
                && name.len() <= 1024
            {
                headers.push((depth, name, index + 1));
            }
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        folders.retain(|(d, _, _)| *d < indent);
        let item = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| trimmed.strip_prefix("+ "))
            .or_else(|| {
                let (n, rest) = trimmed.split_once(". ")?;
                (!n.is_empty() && n.len() <= 9 && n.bytes().all(|b| b.is_ascii_digit()))
                    .then_some(rest)
            })
            .map(str::trim)
            .unwrap_or(trimmed);
        if let Some((name, url)) = link(item) {
            if !safe_link(url).is_ok_and(|clean| clean == url) || url.contains(['<', '>', '"']) {
                p.skip(format!("第 {} 行链接无效或不允许导入", index + 1));
                continue;
            }
            let folder = headers
                .iter()
                .chain(&folders)
                .map(|(_, s, _)| s.as_str())
                .collect::<Vec<_>>()
                .join(" / ");
            let name = if name.trim().is_empty() {
                url
            } else {
                name.trim()
            };
            let record = p.records.len();
            let warnings = p.warnings.len();
            p.add(
                url,
                Record {
                    kind: Kind::Bookmark,
                    title: name.to_string(),
                    url: url.to_string(),
                    folder,
                    ..Record::default()
                },
            )?;
            if p.records.len() > record {
                p.arc_entries
                    .push(describe(index + 1, record, &headers, &folders));
            } else if p.warnings.len() > warnings {
                p.warnings[warnings] = format!("第 {} 行链接信息无效或过长", index + 1);
            }
        } else if item.contains('[')
            || item.contains("://")
            || item.starts_with('<')
            || item.contains('(')
        {
            p.skip(format!("第 {} 行链接格式无法识别", index + 1));
        } else if trimmed != item || item.ends_with([':', '：']) || item.starts_with("**") {
            if item.len() > 1024 || folders.len() >= 16 {
                p.skip(format!("第 {} 行目录过长或过深", index + 1));
            } else {
                folders.push((indent, title(item), index + 1))
            }
        }
    }
    if fence.is_some() {
        p.warn("导出中有未闭合的代码块，块内内容未导入")
    }
    if comment {
        p.warn("导出中有未闭合的注释，注释内内容未导入")
    }
    if p.records.is_empty() {
        p.warn("导出文件中没有可导入的普通网页链接")
    }
    Ok(())
}
