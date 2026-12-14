//! The browser process attaches the target identity to a vetted CEF result.
//! Captures make no network requests; all links are kept as data.
use crate::model::{hash, now_ms};
use crate::{Error, Kind, Record, Result, Scope, safe_link};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const BODY_MAX: usize = 1024 * 1024;
const EXTRAS_MAX: usize = 52 * 1024;
const AUTHOR_MAX: usize = 512;
type Rows = Vec<Vec<String>>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    pub title: String,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Capture {
    pub scope: Scope,
    pub tab: u64,
    pub document: u64,
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub author: String,
    pub url: String,
    pub text: String,
    pub selection: String,
    pub scroll: i64,
    pub links: Vec<Link>,
    pub tables: Vec<Rows>,
    pub truncated: bool,
    pub captured_ms: i64,
    seal: String,
}

fn limited(text: &str, max: usize, truncated: &mut bool) -> String {
    let end = text.floor_char_boundary(max.min(text.len()));
    *truncated |= end < text.len();
    text[..end].replace('\0', "")
}
pub(crate) fn render(s: &str) -> String {
    let mut text = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => text.push_str("&amp;"),
            '<' => text.push_str("&lt;"),
            '>' => text.push_str("&gt;"),
            '\\' | '\u{60}' | '*' | '_' | '[' | ']' | '(' | ')' | '!' | '#' | '|' | '+' | '-'
            | '~' => {
                text.push('\\');
                text.push(c)
            }
            _ => text.push(c),
        }
    }
    text
}
fn cell(s: &str) -> String {
    render(&s.replace(['\n', '\r'], " "))
}
fn author_line(raw: &str, truncated: &mut bool) -> String {
    let clean = limited(raw, AUTHOR_MAX, truncated);
    clean
        .split(|c: char| {
            c.is_whitespace()
                || c.is_control()
                || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
        .filter(|v| !v.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

impl Record {
    /// Page-supplied metadata, not a verified identity. Older anchors without
    /// an author and manually changed bodies intentionally have no attribution.
    pub fn captured_author(&self) -> String {
        if !matches!(self.kind, Kind::Source | Kind::Excerpt)
            || self.anchor.len() > 65_536
            || self.body.trim().is_empty()
        {
            return String::new();
        }
        let Ok(meta) = serde_json::from_str::<Value>(&self.anchor) else {
            return String::new();
        };
        if meta["v"] != 1 || meta["sha256"] != hash(&self.body) {
            return String::new();
        }
        let mut clipped = false;
        author_line(get(&meta, "author"), &mut clipped)
    }

    pub(crate) fn portable_attribution(&self) -> String {
        let author = self.captured_author();
        if author.is_empty() {
            return String::new();
        }
        json!({"v":1,"author":author,"sha256":hash(&self.body)}).to_string()
    }
}
fn get<'a>(value: &'a Value, name: &str) -> &'a str {
    value.get(name).and_then(Value::as_str).unwrap_or_default()
}

impl Capture {
    pub fn from_event(scope: Scope, tab: u64, document: u64, data: &Value) -> Result<Self> {
        if !data.is_object() || data["ok"] != true || tab == 0 || document == 0 {
            return Err(Error::Invalid("网页尚未完成采集"));
        }
        if [
            "private",
            "sensitive",
            "excluded",
            "temporary",
            "password",
            "editable",
            "payment",
            "incognito",
        ]
        .iter()
        .any(|k| data.get(k).is_some_and(|v| v != false && !v.is_null()))
        {
            return Err(Error::Denied);
        }
        let url = get(data, "url");
        if safe_link(url)? != url {
            return Err(Error::Denied);
        }
        let mut truncated = data["truncated"].as_bool().unwrap_or(false);
        let text = limited(get(data, "text"), BODY_MAX, &mut truncated);
        let title = limited(get(data, "title"), 8192, &mut truncated);
        let author = if text.trim().is_empty() {
            String::new()
        } else {
            author_line(get(data, "author"), &mut truncated)
        };
        let selection = limited(get(data, "selection"), BODY_MAX, &mut truncated);
        let scroll = data["scroll"].as_f64().unwrap_or_default().max(0.0) as i64;
        let mut tables = Vec::new();
        let mut budget = EXTRAS_MAX;
        if let Some(items) = data["tables"].as_array() {
            for (index, grid) in items.iter().enumerate() {
                if index >= 12 {
                    truncated = true;
                    break;
                }
                let Some(rows) = grid.as_array() else {
                    continue;
                };
                let mut table = Vec::new();
                for (index, row) in rows.iter().enumerate() {
                    if index >= 512 {
                        truncated = true;
                        break;
                    }
                    let Some(cells) = row.as_array() else {
                        continue;
                    };
                    if cells.is_empty() {
                        continue;
                    }
                    if cells.len() > 64 {
                        truncated = true
                    }
                    let cells: Vec<String> = cells
                        .iter()
                        .take(64)
                        .map(|v| limited(v.as_str().unwrap_or_default(), 2048, &mut truncated))
                        .collect();
                    let bytes = serde_json::to_vec(&cells)?.len() + 4;
                    if bytes > budget {
                        truncated = true;
                        break;
                    }
                    budget -= bytes;
                    table.push(cells)
                }
                if !table.is_empty() {
                    tables.push(table)
                }
            }
        }
        let mut links = Vec::new();
        if let Some(items) = data["links"].as_array() {
            for (index, item) in items.iter().enumerate() {
                if index >= 256 {
                    truncated = true;
                    break;
                }
                let raw = get(item, "url");
                if !safe_link(raw).is_ok_and(|s| s == raw) {
                    truncated = true;
                    continue;
                }
                let link = Link {
                    title: limited(get(item, "title"), 512, &mut truncated),
                    url: raw.into(),
                };
                let bytes = serde_json::to_vec(&link)?.len() + 1;
                if bytes > budget {
                    truncated = true;
                    break;
                }
                budget -= bytes;
                links.push(link)
            }
        }
        if text.trim().is_empty()
            && selection.trim().is_empty()
            && tables.is_empty()
            && links.is_empty()
        {
            return Err(Error::Invalid("没有可保存的正文、选段、表格或链接"));
        }
        let mut captured = Self {
            scope,
            tab,
            document,
            url: url.to_owned(),
            title,
            author,
            text,
            selection,
            scroll,
            links,
            tables,
            truncated,
            captured_ms: now_ms(),
            seal: String::new(),
        };
        captured.seal = captured.fingerprint()?;
        Ok(captured)
    }

    fn fingerprint(&self) -> Result<String> {
        let mut clean = self.clone();
        clean.seal.clear();
        Ok(hash(serde_json::to_vec(&clean)?))
    }
    /// Call when accepting a capture, before it is bound to an operation.
    pub fn verify(&self, scope: Scope, tab: u64, document: u64) -> Result<()> {
        if (self.scope, self.tab, self.document) != (scope, tab, document)
            || self.fingerprint()? != self.seal
        {
            return Err(Error::Changed);
        }
        Ok(())
    }
    pub fn source(&self) -> Result<Record> {
        self.verify(self.scope, self.tab, self.document)?;
        let body = if self.text.trim().is_empty() {
            if self.tables.is_empty() && self.links.is_empty() {
                return Err(Error::Invalid("仅有选区，请保存摘录"));
            }
            self.markdown()
        } else {
            self.text.clone()
        };
        let anchor =
            json!({"v":1,"scroll":self.scroll,"truncated":self.truncated,"links":self.links,
            "tables":self.tables,"author":self.author,"sha256":hash(&body)})
            .to_string();
        Record {
            scope: self.scope,
            kind: Kind::Source,
            tab: self.tab,
            document: self.document,
            title: self.title.clone(),
            url: self.url.clone(),
            body,
            anchor,
            created_ms: self.captured_ms,
            updated_ms: self.captured_ms,
            ..Record::default()
        }
        .validated()
    }
    pub fn excerpt(&self) -> Result<Record> {
        self.verify(self.scope, self.tab, self.document)?;
        if self.selection.trim().is_empty() {
            return Err(Error::Invalid("没有可保存的选段"));
        }
        let start = self.text.find(&self.selection);
        let anchor = json!({"v":1,"scroll":self.scroll,"start":start,
            "truncated":self.truncated,"author":self.author,"sha256":hash(&self.selection)})
        .to_string();
        Record {
            scope: self.scope,
            kind: Kind::Excerpt,
            tab: self.tab,
            document: self.document,
            title: self.title.clone(),
            url: self.url.clone(),
            body: self.selection.clone(),
            anchor,
            created_ms: self.captured_ms,
            updated_ms: self.captured_ms,
            ..Record::default()
        }
        .validated()
    }
    pub fn markdown(&self) -> String {
        let mut out = format!("# {}\n\n", cell(&self.title));
        if !self.author.is_empty() {
            out.push_str(&format!("作者 · {}\n\n", cell(&self.author)));
        }
        out.push_str(&format!(
            "{}\n\n{}\n\n",
            cell(&self.url),
            render(&self.text)
        ));
        for table in &self.tables {
            let width = table.iter().map(Vec::len).max().unwrap_or_default();
            for (i, row) in table.iter().enumerate() {
                out.push('|');
                for j in 0..width {
                    out.push_str(&cell(row.get(j).map(String::as_str).unwrap_or("")));
                    out.push('|')
                }
                out.push('\n');
                if i == 0 {
                    out.push_str(&format!("{}|\n", "| --- ".repeat(width)))
                }
            }
            out.push('\n')
        }
        for link in &self.links {
            out.push_str(&format!("- {} · {}\n", cell(&link.title), cell(&link.url)))
        }
        if self.truncated {
            out.push_str("\n> 本次采集有截断或过滤，未包含全部页面内容。\n")
        }
        out
    }

    /// Explicit table export. Avoid evaluating page-provided formulas.
    pub fn csv(&self, table: usize) -> Result<String> {
        self.verify(self.scope, self.tab, self.document)?;
        let rows = self.tables.get(table).ok_or(Error::Invalid("表格不存在"))?;
        let mut out = String::from("\u{feff}");
        for row in rows {
            for (index, value) in row.iter().enumerate() {
                if index > 0 {
                    out.push(',')
                }
                out.push('"');
                if value.trim_start().starts_with(['=', '+', '-', '@'])
                    || value.starts_with(['\t', '\r', '\n'])
                {
                    out.push('\'')
                }
                out.push_str(&value.replace('"', "\"\""));
                out.push('"');
            }
            out.push_str("\r\n")
        }
        Ok(out)
    }
}
