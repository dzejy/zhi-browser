//! Inert text only. Delimiters can influence weight, colour and alignment.
//! We never resolve HTML, URLs, remote images or commands in model output.
use super::Mode;
use std::ops::Range;
const TICK: char = '\u{60}';
const FENCE: &str = "\u{60}\u{60}\u{60}";
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Text,
    Heading(usize),
    Quote,
    List,
    Code,
    Header,
    Cell,
    Gap,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Face {
    Regular,
    Bold,
    Mono,
}
pub(super) struct Inline {
    pub text: String,
    pub runs: Vec<(Range<usize>, Face)>,
}
impl Inline {
    pub(super) fn plain(text: &str) -> Self {
        Self {
            text: text.to_string(),
            runs: vec![(0..text.len(), Face::Regular)],
        }
    }
    fn parse(input: &str) -> Self {
        let mut line = Self {
            text: String::with_capacity(input.len()),
            runs: vec![],
        };
        let mut plain = 0;
        let mut s = input;
        while !s.is_empty() {
            if s.starts_with('\\')
                && s.as_bytes()
                    .get(1)
                    .is_some_and(|b| b.is_ascii_punctuation())
            {
                line.text.push(s.as_bytes()[1] as char);
                s = &s[2..];
                continue;
            }
            let marker = if s.starts_with("**") {
                Some(("**", Face::Bold))
            } else if s.starts_with(TICK) {
                Some(("\u{60}", Face::Mono))
            } else {
                None
            };
            if let Some((m, style)) = marker
                && let Some(end) = s[m.len()..].find(m)
                && end > 0
                && line.runs.len() < 2048
            {
                if line.text.len() > plain {
                    line.runs.push((plain..line.text.len(), Face::Regular))
                }
                let a = line.text.len();
                line.text.push_str(&s[m.len()..m.len() + end]);
                plain = line.text.len();
                line.runs.push((a..plain, style));
                s = &s[2 * m.len() + end..];
                continue;
            }
            let ch = s.chars().next().unwrap();
            line.text.push(ch);
            s = &s[ch.len_utf8()..]
        }
        if line.text.len() > plain || line.runs.is_empty() {
            line.runs.push((plain..line.text.len(), Face::Regular))
        }
        line
    }
}
pub(super) struct Part {
    pub kind: Kind,
    pub columns: Vec<Inline>,
}
fn cells(line: &str) -> Vec<&str> {
    line.trim()
        .trim_start_matches('|')
        .trim_end_matches('|')
        .split('|')
        .map(str::trim)
        .collect()
}
fn divider(row: &str, n: usize) -> bool {
    let cols = cells(row);
    (2..=12).contains(&n)
        && cols.len() == n
        && cols.iter().all(|v| {
            let z = v.trim_matches(':');
            z.len() >= 3 && z.bytes().all(|c| c == b'-')
        })
}
fn chunk(text: &str, cols: usize, parts: &mut Vec<Part>) {
    let lines = text
        .split('\n')
        .map(|s| s.trim_end_matches('\r'))
        .collect::<Vec<_>>();
    let mut i = 0;
    let mut closing = None;
    while let Some(&raw) = lines.get(i) {
        let s = raw.trim_start();
        i += 1;
        if let Some(end) = closing {
            if s.starts_with(end) {
                closing = None;
                continue;
            }
            parts.push(Part {
                kind: Kind::Code,
                columns: vec![Inline::plain(raw)],
            });
            continue;
        }
        if s.starts_with(FENCE) || s.starts_with("~~~") {
            closing = Some(if s.starts_with(FENCE) { FENCE } else { "~~~" });
            let info = s[3..].trim();
            if !info.is_empty() {
                parts.push(Part {
                    kind: Kind::Header,
                    columns: vec![Inline::plain(info)],
                })
            }
            continue;
        }
        if raw.contains('|')
            && let Some(next) = lines.get(i)
            && next.contains('|')
        {
            let header = cells(raw);
            let n = header.len();
            if divider(next, n) {
                i += 1;
                let end = lines[i..]
                    .iter()
                    .take_while(|s| s.contains('|') && cells(s).len() == n)
                    .count()
                    + i;
                for start in (0..n).step_by(cols) {
                    let keys = &header[start..n.min(start + cols)];
                    parts.push(Part {
                        kind: Kind::Header,
                        columns: keys.iter().map(|s| Inline::parse(s)).collect(),
                    });
                    for line in &lines[i..end] {
                        let input = cells(line);
                        parts.push(Part {
                            kind: Kind::Cell,
                            columns: input[start..n.min(start + cols)]
                                .iter()
                                .map(|s| Inline::parse(s))
                                .collect(),
                        });
                    }
                }
                i = end;
                continue;
            }
        }
        let hashes = s.bytes().take_while(|&ch| ch == b'#').count();
        let (kind, value) = if s.is_empty() {
            (Kind::Gap, s.to_owned())
        } else if (1..=6).contains(&hashes) && s[hashes..].starts_with(' ') {
            (Kind::Heading(hashes), s[hashes..].trim_start().to_owned())
        } else if let Some(v) = s.strip_prefix("> ") {
            (Kind::Quote, v.to_owned())
        } else if s.starts_with("- ") || s.starts_with("* ") {
            (Kind::List, format!("•  {}", &s[2..]))
        } else {
            (Kind::Text, raw.to_owned())
        };
        parts.push(Part {
            kind,
            columns: vec![Inline::parse(&value)],
        })
    }
}
pub(super) fn parse(mode: Mode, text: &str, width: f32) -> Vec<Part> {
    let mut parts = vec![];
    let cols = ((width / 112.) as usize).clamp(2, 7);
    match mode {
        Mode::Markdown => chunk(text, cols, &mut parts),
        Mode::Table => {
            let rows = text
                .lines()
                .map(|line| line.split('\t').collect::<Vec<_>>())
                .collect::<Vec<_>>();
            let max = rows.iter().map(Vec::len).max().unwrap_or(0);
            for start in (0..max).step_by(cols) {
                for (n, row) in rows.iter().enumerate() {
                    let mut columns = vec![];
                    for c in start..(start + cols).min(max) {
                        columns.push(Inline::plain(row.get(c).copied().unwrap_or("")))
                    }
                    parts.push(Part {
                        kind: if n == 0 { Kind::Header } else { Kind::Cell },
                        columns,
                    });
                }
            }
        }
        _ => {
            for line in text.split('\n') {
                let raw = line.trim_end_matches('\r');
                parts.push(Part {
                    kind: if raw.is_empty() {
                        Kind::Gap
                    } else {
                        Kind::Text
                    },
                    columns: vec![Inline::plain(raw)],
                });
            }
        }
    }
    parts
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unicode_runs_are_consecutive_utf8() {
        let v =
            Inline::parse("**雪山** 混排 e\u{301}、**🌟**、\u{60}let 密 = 1\u{60} 与 \\*转义\\*");
        assert_eq!(v.text, "雪山 混排 e\u{301}、🌟、let 密 = 1 与 *转义*");
        let mut a = 0;
        for (r, _) in v.runs {
            assert_eq!(r.start, a);
            assert!(v.text.get(r.clone()).is_some());
            a = r.end
        }
        assert_eq!(a, v.text.len())
    }
    #[test]
    fn literal_and_table_reflow() {
        let s = "## 文档\n| 标题 | 发布 | 标签 |\n| --- | :---: | --- |\n| A | 现在 | **三** |\n\na|b\n~~~rust\n**a**\n~~~\n> 结语";
        let p = parse(Mode::Markdown, s, 220.);
        assert_eq!(p[0].kind, Kind::Heading(2));
        assert_eq!(p[2].columns.len(), 2);
        assert_eq!(p[4].columns[0].text, "三");
        assert_eq!(p[6].columns[0].text, "a|b");
        assert_eq!(p[8].columns[0].text, "**a**");
        assert_eq!(p[9].kind, Kind::Quote);
        let literal = parse(Mode::Paragraph, s, 310.);
        assert_eq!(literal[0].columns[0].text, "## 文档")
    }
}
