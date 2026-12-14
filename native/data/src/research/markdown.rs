//! Explicit, one-record export. Never serialise internal anchors, dormant
//! versions, attachments or the rest of a cited document.
use super::{CitationState, Error, Kind, Result, Scope, Store, cite, lookup};
use crate::capture::render;
use rusqlite::{Transaction, TransactionBehavior};
use std::path::Path;

fn clean(s: &str, inline: bool) -> String {
    let mut text = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\n' if !inline => text.push('\n'),
            '\r' => {}
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => {}
            c if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') => text.push(' '),
            c => text.push(c),
        }
    }
    render(&text)
}
fn origin(raw: &str) -> Result<String> {
    if raw.is_empty() || crate::model::internal_route(raw) {
        return Ok(String::new());
    }
    let url = crate::safe_link(raw)?;
    Ok(format!("来源 · {}\n\n", clean(&url, true)))
}

impl Store {
    /// Re-read both the selected revision and its citations while holding the
    /// writer reservation. A pending deletion cannot be replayed via UI cache.
    pub fn export_markdown(&self, scope: Scope, id: u64, version: u64, path: &Path) -> Result<()> {
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
        {
            return Err(Error::Invalid("请指定新的 .md 文件"));
        }
        let tx = Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;
        let row = lookup(&tx, scope, id)?
            .filter(|v| v.version == version)
            .ok_or(Error::Conflict)?;
        if row.private || row.excluded || row.body.trim().is_empty() {
            return Err(Error::Denied);
        }
        let title = if row.title.trim().is_empty() {
            "未命名资料"
        } else {
            &row.title
        };
        let mut text = format!("# {}\n\n版本 · v{version}\n\n", clean(title, true));
        let author = row.captured_author();
        if !author.is_empty() {
            text.push_str(&format!("网页署名 · {}\n\n", clean(&author, true)));
        }
        text.push_str(&origin(&row.url)?);
        text.push_str(&clean(&row.body, false));
        text.push('\n');
        if row.kind == Kind::Note {
            let citations = cite::read(&tx, &row)?;
            if !citations.is_empty() {
                text.push_str("\n## 引文与出处\n");
            }
            for (index, c) in citations.into_iter().enumerate() {
                let state = match c.state {
                    CitationState::Current => "原文一致",
                    CitationState::Moved => "段落移动",
                    CitationState::Changed => "原文已变化",
                    CitationState::Ambiguous => "多处匹配",
                    CitationState::Missing => {
                        text.push_str(&format!("\n### {} · 原资料已移除\n", index + 1));
                        continue;
                    }
                };
                text.push_str(&format!(
                    "\n### {} · {}\n\n原资料 v{} · 第 {} 行 · {state}\n\n",
                    index + 1,
                    clean(&c.title, true),
                    c.version,
                    c.old_line + 1
                ));
                if c.conclusion_changed {
                    text.push_str("笔记有改动，请重新核对引文。\n\n");
                } else {
                    text.push_str(&format!("对应笔记第 {} 行\n\n", c.line + 1));
                }
                text.push_str(&origin(&c.url)?);
                for line in clean(&c.quote, false).lines() {
                    text.push_str("> ");
                    text.push_str(line);
                    text.push('\n');
                }
            }
        }
        if text.len() > 32 * 1024 * 1024 {
            return Err(Error::Invalid("请先拆分资料，单份 Markdown 最大 32 MiB"));
        }
        crate::local_path::write_local_new(path, text.as_bytes())?;
        tx.commit()?;
        Ok(())
    }
}
