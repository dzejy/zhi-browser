//! On-device comparison and Markdown packets. Access is bound to the exact
//! draft the person opened. This module never submits a provider request.
use super::*;
mod change;

const NOTE_LIMIT: usize = 4 * 1024 * 1024;
const TOO_LARGE: &str = "笔记超过 4 MiB，请减少资料或分批保存";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Open,
    Choose(Id, usize, usize),
    Compare(Id),
    Page(Id, usize),
    Save(Id, bool),
}
pub(super) fn action(a: Action) -> Intent {
    cmd(A::Local(a))
}

pub(super) struct Review {
    token: Id,
    sources: Vec<(Id, u64, Target, Kind, Option<Stamp>)>,
    selected: [Option<usize>; 2],
    changes: Option<change::Change>,
}
fn comparable(p: &Paper) -> bool {
    p.item.kind != Kind::Image && !p.item.body.is_empty()
}
fn source(p: &Paper) -> (Id, u64, Target, Kind, Option<Stamp>) {
    (
        p.item.id,
        p.item.version,
        p.item.target,
        p.item.kind,
        p.stamp.clone(),
    )
}
impl Review {
    fn new(token: Id, d: &Draft) -> Self {
        let mut available = d
            .papers
            .iter()
            .enumerate()
            .filter_map(|(i, p)| comparable(p).then_some(i));
        Self {
            token,
            sources: d.papers.iter().map(source).collect(),
            selected: [available.next(), available.next()],
            changes: None,
        }
    }
    fn matches(&self, d: &Draft, token: Id) -> bool {
        token == self.token
            && d.pending == 0
            && d.papers.iter().map(source).eq(self.sources.iter().cloned())
    }
    fn pair<'a>(&self, d: &'a Draft) -> Fallible<[&'a Material; 2]> {
        let [Some(i), Some(j)] = self.selected else {
            return Err("请先选择两份文本资料".into());
        };
        let [Some(a), Some(b)] = [d.papers.get(i), d.papers.get(j)] else {
            return Err("原资料已移除".into());
        };
        if i == j || !comparable(a) || !comparable(b) {
            return Err("请选择不同的两份文本资料".into());
        }
        Ok([&a.item, &b.item])
    }
}

fn current(c: &Core, k: Key) -> Fallible<&Draft> {
    let d = c.lab.drafts.get(&k).ok_or("没有已选资料")?;
    if c.b.scope_private(k.scope())
        || d.papers.is_empty()
        || d.papers.iter().any(|p| scope(p.item.target) != k.scope())
    {
        return Err("原项目已关闭或资料已变化，请重新选择".into());
    }
    if d.pending != 0 || c.lab.acquiring(k) {
        return Err("正在核对资料，稍后再试".into());
    }
    Ok(d)
}

/// Both provider requests and saved results depend on the same committed
/// permissions. A late edit or revocation can reach the storage queue
/// before its UI notification arrives. Re-read it here in both paths.
pub(super) fn recheck(
    db: &zhi_data::Store,
    s: Scope,
    stamps: &[Stamp],
    sites: &HashSet<String>,
) -> Fallible {
    check_sources(
        s,
        stamps,
        sites,
        |id| db.get(s, id).map_err(err),
        |site| db.site_excluded(s, site).map_err(err),
    )
}

fn check_sources(
    s: Scope,
    stamps: &[Stamp],
    sites: &HashSet<String>,
    load: impl Fn(Id) -> Fallible<Option<Record>>,
    excluded: impl Fn(&str) -> Fallible<bool>,
) -> Fallible {
    let blocked = || "网站已排除，操作已取消。请移除这份资料后再试".to_owned();
    for site in sites {
        if excluded(site)? {
            return Err(blocked());
        }
    }
    for source in stamps {
        let r = load(source.id)?.ok_or("原资料已删除，操作已取消")?;
        if r.scope != s || r.id == 0 || r.version == 0 || r.private || r.excluded {
            return Err("原资料不再可用，请重新选择".into());
        }
        let actual = if source.local_origin.is_some() {
            memory::attached(&r)
        } else {
            memory::pin(&r)
        };
        if *source != actual {
            return Err("原资料版本或来源已变化，请重新选择".into());
        }
        if excluded(&r.url)? {
            return Err(blocked());
        }
    }
    Ok(())
}

pub(super) fn save_checked(c: &mut Core, k: Key, title: &str, body: String) -> Fallible {
    let d = current(c, k)?;
    let stamps: Vec<_> = d.papers.iter().filter_map(|p| p.stamp.clone()).collect();
    let sites: HashSet<_> = d
        .papers
        .iter()
        .filter(|p| p.stamp.is_none() && !p.item.url.is_empty())
        .map(|p| p.item.url.clone())
        .collect();
    let s = k.scope();
    let row = Record {
        scope: s,
        kind: RecordKind::Note,
        title: title.into(),
        body,
        tab: k.target.tab,
        document: k.target.document,
        ..Default::default()
    };
    save_record(c, k, row, None, stamps, sites)
}

pub(super) fn save_record(
    c: &mut Core,
    k: Key,
    row: Record,
    run: Option<StudySave>,
    stamps: Vec<Stamp>,
    sites: HashSet<String>,
) -> Fallible {
    let s = k.scope();
    if row.body.len() > NOTE_LIMIT {
        return Err(TOO_LARGE.into());
    }
    let kind = if StudySave::archive(run).is_some() {
        RecordKind::Task
    } else {
        RecordKind::Note
    };
    if c.b.scope_private(s) || row.scope != s || row.kind != kind || row.private || row.excluded {
        return Err("原工作区或身份已失效，本次未保存".into());
    }
    if c.lab.storage.values().any(|op| {
        matches!(op,Persistence::Save(other,task)
        if *task==run && if run.is_some(){other.scope()==s}else{*other==k})
    }) {
        return Err("此项仍在保存，请等待结果".into());
    }
    let operation = c.ticket();
    c.store.run(k.window, operation, move |db| {
        recheck(db, s, &stamps, &sites)?;
        let record = db.save(&row).map_err(err)?;
        Ok(Update::Committed { operation, record })
    })?;
    c.lab.storage.insert(operation, Persistence::Save(k, run));
    c.lab.msg(k, "正在核对原资料并保存", Tone::Subtle);
    Ok(())
}

// External Markdown viewers can interpret image or HTML syntax in a
// document title as content. Keep metadata literal in the saved note.
fn label(text: &str) -> String {
    let mut safe = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii_punctuation() && c != '-' && c != '.' && c != '/' && c != ':' {
            safe.push('\\');
        }
        safe.push(if c.is_control() { ' ' } else { c });
    }
    safe
}
fn packet(d: &Draft) -> Fallible<String> {
    use sha2::{Digest, Sha256};
    use std::fmt::Write;
    let mut text = String::from("# 本地研究资料包\n\n");
    text.push_str("只包含手选的文字资料。摘要值按各段原始 UTF-8 正文计算。\n");
    for (i, p) in d.papers.iter().enumerate().filter(|(_, p)| comparable(p)) {
        let m = &p.item;
        if m.body.len() + text.len() > NOTE_LIMIT {
            return Err(TOO_LARGE.into());
        }
        let _ = writeln!(
            text,
            "\n## [{}] {} · {}\n\n版本 {}{}\n\n{}\n\n正文 {} 字节 · SHA-256 {:x}\n",
            i + 1,
            m.kind.label(),
            label(&m.title),
            m.version,
            if m.truncated { " · 已截短" } else { "" },
            label(&m.url),
            m.body.len(),
            Sha256::digest(m.body.as_bytes())
        );
        // A page may itself contain Markdown, HTML or remote image links.
        // Retain them as quoted source text in any exported Markdown.
        let mut cr = false;
        for line in m.body.split_inclusive(['\r', '\n']) {
            if text.len() + line.len() + 5 > NOTE_LIMIT {
                return Err(TOO_LARGE.into());
            }
            if !cr || line != "\n" {
                text.push_str("    ");
            }
            text.push_str(line);
            cr = line.ends_with('\r');
        }
        if !m.body.ends_with('\n') {
            text.push('\n');
        }
    }
    Ok(text)
}

impl Shell {
    pub(super) fn lab_local_action(&mut self, c: &mut Core, k: Key, a: Action) -> Fallible {
        if self.lab_ui.confirm.is_some() {
            return Err("请先结束发送核对".into());
        }
        let section = self.lab_ui.section;
        let id = match a {
            Action::Open if matches!(section, Section::Home | Section::Materials) => {
                let token = c.ticket();
                let d = current(c, k)?;
                if !d.papers.iter().any(comparable) {
                    return Err("资料包需要至少一份文字资料".into());
                }
                self.lab_ui.local = Some(Review::new(token, d));
                self.lab_go(Section::Packet);
                return Ok(());
            }
            Action::Choose(id, ..)
            | Action::Compare(id)
            | Action::Page(id, _)
            | Action::Save(id, _) => id,
            _ => return Err("请先打开当前草稿".into()),
        };
        let d = current(c, k)?;
        let r = self
            .lab_ui
            .local
            .as_mut()
            .filter(|r| r.matches(d, id))
            .ok_or("资料已变化，请重新核对")?;
        match a {
            Action::Choose(_, side, i)
                if section == Section::Packet
                    && side < 2
                    && d.papers.get(i).is_some_and(comparable) =>
            {
                if r.selected[1 - side] == Some(i) {
                    r.selected.swap(0, 1)
                } else {
                    r.selected[side] = Some(i)
                }
                r.changes = None;
            }
            Action::Compare(_) if section == Section::Packet => {
                let [left, right] = r.pair(d)?;
                r.changes = Some(change::Change::new(&left.body, &right.body)?);
                self.lab_go(Section::Delta);
            }
            Action::Page(_, page) if section == Section::Delta => {
                self.lab_ui.source_page = page;
                if let Some(l) = self.lab_scroll() {
                    l.scroll = 0.
                }
            }
            Action::Save(_, false) if section == Section::Packet => {
                let text = packet(d)?;
                save_checked(c, k, "本地研究资料包", text)?;
            }
            Action::Save(_, true) if section == Section::Delta => {
                let pair = r.pair(d)?;
                let text = r.changes.as_ref().ok_or("请先对照两份资料")?.report(pair);
                save_checked(c, k, "本地文本对照", text)?;
            }
            _ => return Err("原操作已失效，请返回资料包".into()),
        }
        Ok(())
    }

    pub(super) fn lab_local_panel(&self, c: &Core, k: Key, page: Section, m: &mut Panel) {
        let Ok(d) = current(c, k) else {
            m.status("资料正在核对或已移除，请返回草稿", Tone::Warn);
            return;
        };
        let Some(r) = self.lab_ui.local.as_ref().filter(|r| r.matches(d, r.token)) else {
            m.status("资料已变化，请返回草稿重新选择", Tone::Warn);
            m.key("返回草稿", cmd(A::Overview));
            return;
        };
        let id = r.token;
        if page == Section::Packet {
            m.title = "本地资料包".into();
            let n = d.papers.iter().filter(|p| comparable(p)).count();
            m.section(format!("文字 {n} 项   ·   不调用模型"));
            m.explain(
                "只保存所选文字、来源、版本与校验值。截图留在草稿中。可在资料库导出笔记。",
                Tone::Subtle,
            );
            m.key(
                "将资料包存为 Markdown 笔记",
                action(Action::Save(id, false)),
            );
            if let [Some(before), Some(after)] = r.selected {
                m.line();
                m.section(format!(
                    "文本对照   ·   第 {} 项与第 {} 项",
                    before + 1,
                    after + 1
                ));
                m.key("查看两份文本的差异", action(Action::Compare(id)));
            } else {
                m.label("再选一份文本，可按行查看差异");
            }
            m.key("继续选择资料", cmd(A::Go(Section::Materials)));
            for (i, p) in d.papers.iter().enumerate().filter(|(_, p)| comparable(p)) {
                m.button(
                    &(i + 1).to_string(),
                    short(&p.item.title, 25),
                    format!(
                        "版本 {}{}",
                        p.item.version,
                        if p.item.truncated { " · 截短" } else { "" }
                    ),
                    cmd(A::Go(Section::Source(i))),
                );
                if n > 1 {
                    m.keys([
                        (
                            "原文",
                            action(Action::Choose(id, 0, i)),
                            r.selected[0] == Some(i),
                        ),
                        (
                            "对照",
                            action(Action::Choose(id, 1, i)),
                            r.selected[1] == Some(i),
                        ),
                    ])
                }
            }
            return;
        }
        m.title = "本地文本对照".into();
        let (Ok(pair), Some(delta)) = (r.pair(d), &r.changes) else {
            m.status("请选择需要对照的两项资料", Tone::Warn);
            return;
        };
        for (side, p) in pair.iter().enumerate() {
            m.button(
                "",
                format!("{}   {}", ["原文", "对照"][side], short(&p.title, 20)),
                format!("版本 {}", p.version),
                cmd(A::Go(Section::Source(r.selected[side].unwrap_or(0)))),
            );
        }
        if pair.iter().any(|p| p.truncated) {
            m.status("含截短资料，以下仅比较所选片段", Tone::Warn)
        }
        m.section(delta.summary());
        m.explain(
            "依次匹配完全相同的行。换行格式不计，移位的行按移除和新增显示。",
            Tone::Subtle,
        );
        m.key("将对照结果存为笔记", action(Action::Save(id, true)));
        const STEP: usize = 8;
        let pages = delta.entries.len().div_ceil(STEP).max(1);
        let at = self.lab_ui.source_page.min(pages - 1);
        if pages > 1 {
            m.label(format!("差异   {} / {}", at + 1, pages));
            m.keys([
                (
                    "上一组",
                    action(Action::Page(id, at.saturating_sub(1))),
                    false,
                ),
                (
                    "下一组",
                    action(Action::Page(id, (at + 1).min(pages - 1))),
                    false,
                ),
            ]);
        }
        for e in delta.entries.iter().skip(at * STEP).take(STEP) {
            let body = &pair[e.side].body[e.body.clone()];
            m.status(
                format!(
                    "{} · 第 {} 行{}",
                    ["移除", "新增"][e.side],
                    e.number,
                    if e.continued { " · 续" } else { "" }
                ),
                [Tone::Warn, Tone::Good][e.side],
            );
            m.paragraph(if body.is_empty() {
                "（空行）"
            } else {
                body
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(id: Id, text: &str) -> Paper {
        Paper {
            item: Material::text(
                id,
                Target {
                    workspace: 1,
                    environment: 2,
                    tab: 3,
                    document: 4,
                },
                "样本文档",
                "https://example.invalid/?q=omitted",
                text,
            ),
            thumbnail: None,
            stamp: None,
        }
    }
    #[test]
    fn output_and_send_recheck_record_version_scope_origin_and_exclusion() {
        let s = Scope {
            workspace: 4,
            environment: 11,
        };
        let url = "https://example.invalid/item";
        let saved = Record {
            scope: s,
            id: 5,
            version: 7,
            url: url.into(),
            body: "明确选中的原资料".into(),
            ..Default::default()
        };
        let stamps = [memory::attached(&saved)];
        let sites = HashSet::new();
        let check = |record: Option<Record>| {
            check_sources(s, &stamps, &sites, |_| Ok(record.clone()), |_| Ok(false))
        };
        assert!(check(Some(saved.clone())).is_ok());
        assert!(check(None).is_err());
        for edited in [
            Record {
                id: 6,
                ..saved.clone()
            },
            Record {
                version: 8,
                ..saved.clone()
            },
            Record {
                scope: Scope {
                    environment: 12,
                    ..s
                },
                ..saved.clone()
            },
            Record {
                body: "替换内容".into(),
                ..saved.clone()
            },
            Record {
                url: "https://other.invalid/item".into(),
                ..saved.clone()
            },
            Record {
                private: true,
                ..saved.clone()
            },
            Record {
                excluded: true,
                ..saved.clone()
            },
        ] {
            assert!(check(Some(edited)).is_err())
        }
        assert!(
            check_sources(
                s,
                &stamps,
                &sites,
                |_| Ok(Some(saved.clone())),
                |site| Ok(site == url)
            )
            .is_err()
        );
        let sites = HashSet::from([url.to_owned()]);
        assert!(check_sources(s, &[], &sites, |_| unreachable!(), |site| Ok(site == url)).is_err());
        assert!(
            check_sources(
                s,
                &stamps,
                &sites,
                |_| unreachable!(),
                |_| Err("读取失败".into())
            )
            .is_err()
        );
    }
    #[test]
    fn packets_preserve_original_line_endings_and_reject_replacements() {
        let mut d = Draft {
            papers: vec![sample(4, "甲\r\n乙\r![图](x)"), sample(8, "丙")],
            ..Default::default()
        };
        d.papers[0].item.title = "![标签](x)".into();
        let r = Review::new(91, &d);
        assert!(r.matches(&d, 91));
        assert!(!r.matches(&d, 92));
        let text = packet(&d).unwrap();
        assert!(text.contains("    甲\r\n    乙\r    ![图](x)"));
        assert!(text.contains(r"\!\[标签\]\(x\)"));
        assert_eq!(text.matches("SHA-256 ").count(), 2);
        assert!(!text.contains("?q="));
        d.papers.swap(0, 1);
        assert!(!r.matches(&d, 91));
        d.papers.swap(0, 1);
        d.papers[1].item.version += 1;
        assert!(!r.matches(&d, 91));
        d.papers.pop();
        assert!(!r.matches(&d, 91));
    }
}
