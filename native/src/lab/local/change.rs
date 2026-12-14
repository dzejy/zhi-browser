//! Keep offsets into the two versioned sources. No second copy of a
//! deleted note or a blocked site's text survives in the view.
use super::*;
use std::ops::Range;

#[derive(Clone, Debug)]
pub(super) struct Entry {
    pub side: usize,
    pub number: usize,
    pub body: Range<usize>,
    pub continued: bool,
}

#[derive(Debug, Default)]
pub(super) struct Change {
    pub counts: [usize; 2],
    pub entries: Vec<Entry>,
}

fn lines(source: &str) -> Fallible<Vec<(usize, &str)>> {
    let mut result = Vec::new();
    let mut offset = 0;
    for line in source.split_inclusive('\n') {
        if result.len() >= 32_768 {
            return Err("资料超过 32768 行，请先选取需要对照的段落".into());
        }
        let body = line
            .strip_suffix("\r\n")
            .or_else(|| line.strip_suffix('\n'))
            .unwrap_or(line);
        result.push((offset, body));
        offset += line.len();
    }
    Ok(result)
}

impl Change {
    fn push(&mut self, side: usize, number: usize, (offset, line): (usize, &str)) {
        self.counts[side] += 1;
        let mut start = 0;
        loop {
            let end = line.floor_char_boundary((start + 1024).min(line.len()));
            self.entries.push(Entry {
                side,
                number,
                body: offset + start..offset + end,
                continued: start != 0,
            });
            if end == line.len() {
                break;
            }
            start = end;
        }
    }

    pub fn new(a: &str, b: &str) -> Fallible<Self> {
        if a.len() + b.len() > 2 * 1024 * 1024 {
            return Err("两份文本共超过 2 MiB，请先选取需要对照的段落".into());
        }
        let old = lines(a)?;
        let new = lines(b)?;
        // Match equal lines in order. Each duplicate occupies one position
        // only. Moved lines appear as a deletion and an insertion. Bound
        // memory and time even for unrelated documents with repeated text.
        let mut positions: HashMap<&str, VecDeque<usize>> = HashMap::new();
        for (index, (_, body)) in new.iter().enumerate() {
            positions.entry(body).or_default().push_back(index)
        }
        let mut result = Self::default();
        let mut j = 0;
        for (i, &line) in old.iter().enumerate() {
            let matching = positions.get_mut(line.1).and_then(|remaining| {
                while remaining.front().is_some_and(|index| *index < j) {
                    remaining.pop_front();
                }
                remaining.pop_front()
            });
            if let Some(index) = matching {
                while j < index {
                    result.push(1, j + 1, new[j]);
                    j += 1;
                }
                j += 1;
            } else {
                result.push(0, i + 1, line);
            }
        }
        while j < new.len() {
            result.push(1, j + 1, new[j]);
            j += 1;
        }
        Ok(result)
    }

    pub fn summary(&self) -> String {
        if self.entries.is_empty() {
            "按行对照没有变化".into()
        } else {
            format!(
                "移除 {} 行   ·   新增 {} 行",
                self.counts[0], self.counts[1]
            )
        }
    }

    pub fn report(&self, sources: [&Material; 2]) -> String {
        use std::fmt::Write;
        let mut body = format!("# 本地文本对照\n\n{}\n\n", self.summary());
        for (name, source) in ["原文", "对照"].into_iter().zip(sources) {
            let _ = writeln!(
                body,
                "{name} · {} · 版本 {}{}\n\n{}\n",
                label(&source.title),
                source.version,
                if source.truncated {
                    " · 仅所选片段"
                } else {
                    ""
                },
                label(&source.url)
            );
        }
        body.push_str("按行顺序匹配，换行格式不计。移位的行按移除和新增列出。\n");
        for entry in &self.entries {
            if !entry.continued {
                let _ = write!(
                    body,
                    "\n\n{} · 第 {} 行\n\n    ",
                    ["移除", "新增"][entry.side],
                    entry.number
                );
            }
            body.push_str(&sources[entry.side].body[entry.body.clone()]);
        }
        body.push('\n');
        body
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn order_duplicates_lines_and_unicode_are_preserved() {
        assert!(Change::new("A\r\nB\n", "A\nB").unwrap().entries.is_empty());
        let change = Change::new("甲\r\n乙\r\n乙\r\n", "甲\n乙\n丙").unwrap();
        assert_eq!(change.counts, [1, 1]);
        assert_eq!(change.entries[0].number, 3);
        assert_eq!(change.entries[1].number, 3);
        assert_eq!(Change::new("甲\n乙", "乙\n甲").unwrap().counts, [1, 1]);
        assert_eq!(Change::new("A\n\nB", "A\nB").unwrap().counts, [1, 0]);
        let long = "字🦉".repeat(1230);
        let delta = Change::new("", &long).unwrap();
        assert_eq!(delta.counts, [0, 1]);
        let reconstructed: String = delta
            .entries
            .iter()
            .map(|e| &long[e.body.clone()])
            .collect();
        assert_eq!(long, reconstructed);
        assert!(Change::new(&"\n".repeat(32_769), "").is_err());
    }
}
