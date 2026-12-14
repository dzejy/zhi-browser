//! Local comparison of answers from a single immutable round. Counts refer
//! to text and citations, never to truth, authority or permission to share.
use super::*;

fn paging(m: &mut Panel, total: usize, offset: usize, stride: usize) -> usize {
    let last = total.saturating_sub(1) / stride;
    let page = offset.min(last);
    if last > 0 {
        m.label(format!("第 {} / {} 页", page + 1, last + 1));
        let mut keys = Vec::new();
        if page > 0 {
            keys.push(("上一页".into(), out(O::Page(page - 1)), false));
        }
        if page < last {
            keys.push(("下一页".into(), out(O::Page(page + 1)), false));
        }
        m.chips(keys, 2);
    }
    page * stride
}

pub(super) fn references(m: &mut Panel, r: &Run, i: usize, page: usize) {
    let Ok(col) = r.col(i) else {
        m.label("找不到原回答");
        return;
    };
    let refs = r.study.citation_index(i);
    m.title = "引文核对".into();
    m.section(short(&sender(col), 36));
    if refs.is_empty() {
        m.label("没有可核对的编号引文");
        return;
    }
    let start = paging(m, refs.len(), page, 12);
    let mut lines = col.text().lines().enumerate().peekable();
    for (j, cite) in refs.iter().enumerate().skip(start).take(12) {
        while lines.peek().is_some_and(|(n, _)| *n < cite.conclusion_line) {
            lines.next();
        }
        if let Some((_, line)) = lines.peek() {
            m.paragraph(short(line, 180));
        }
        m.button(
            &format!("[{}]", cite.number),
            format!(
                "第 {} 行 · {}",
                cite.conclusion_line + 1,
                location(cite.location)
            ),
            verdict(
                r.verdicts
                    .get(&(i, j))
                    .copied()
                    .unwrap_or(Verdict::Unverified),
            ),
            cmd(A::Go(Section::Evidence(r.study.id(), i, j))),
        );
    }
    if refs.len() == 512 {
        m.label("仅为前 512 条引用建立核对索引，完整回答仍可查阅");
    }
}

fn total(mut counts: impl Iterator<Item = Option<u64>>) -> String {
    let mut seen = 0usize;
    let mut missing = 0usize;
    let sum = counts.by_ref().fold(0u128, |s, v| match v {
        Some(n) => {
            seen += 1;
            s + n as u128
        }
        None => {
            missing += 1;
            s
        }
    });
    match (seen, missing) {
        (0, _) => "未知".into(),
        (_, 0) => sum.to_string(),
        (_, n) => format!("已知 {sum}，{n} 项未知"),
    }
}
fn verdict_counts(r: &Run, i: usize, source: usize) -> String {
    let mut positions = [0usize; 4];
    for (j, cite) in r.study.citation_index(i).iter().enumerate() {
        if source != 0 && cite.number != source {
            continue;
        }
        let n = match r
            .verdicts
            .get(&(i, j))
            .copied()
            .unwrap_or(Verdict::Unverified)
        {
            Verdict::Supported => 0,
            Verdict::Disputed => 1,
            Verdict::Insufficient => 2,
            Verdict::Unverified => 3,
        };
        positions[n] += 1;
    }
    let [yes, doubt, unknown, open] = positions;
    if yes + doubt + unknown + open == 0 {
        "无编号引文".into()
    } else {
        format!("已证实 {yes} · 有疑点 {doubt} · 无法核实 {unknown} · 待核对 {open}")
    }
}

pub(super) fn answers(m: &mut Panel, r: &Run, source: usize, page: usize) {
    let id = r.study.id();
    let cols = r.study.columns();
    m.title = "本地对比".into();
    m.section(short(&r.title, 40));
    if cols.len() < 2 {
        m.label("本轮没有其他回答");
        return;
    }
    let completed = cols
        .iter()
        .filter(|c| c.state() == AiState::Completed)
        .count();
    let stopped = cols
        .iter()
        .filter(|c| c.state().is_terminal() && c.state() != AiState::Completed)
        .count();
    let active = cols.len() - completed - stopped;
    m.label(format!(
        "完成 {completed} · 未完成 {stopped} · 进行中 {active}"
    ));
    let input = total(
        cols.iter()
            .map(|c| c.event.as_ref().and_then(|e| e.usage.input)),
    );
    let output = total(
        cols.iter()
            .map(|c| c.event.as_ref().and_then(|e| e.usage.output)),
    );
    m.label(format!("本轮令牌 · 输入 {input} · 输出 {output}"));
    m.key(
        if source == 0 {
            "并排阅读两份回答"
        } else {
            "并排核对同一来源"
        },
        cmd(A::Go(Section::Parallel(id, source, [0, 1]))),
    );
    m.explain("没有向其他模型转发。按同一份来源逐条比较结论。标注来自人工复核，模型意见相同不能证明内容可靠。",Tone::Subtle);
    let mut choices = vec![(
        "总览".into(),
        cmd(A::Go(Section::Compare(id, 0))),
        source == 0,
    )];
    for (index, item) in r.study.materials().iter().enumerate() {
        let n = index + 1;
        choices.push((
            format!("[{n}] {}", short(&item.title, 9)),
            cmd(A::Go(Section::Compare(id, n))),
            source == n,
        ));
    }
    if choices.len() > 1 {
        m.chips(choices, 2);
    }
    if source != 0 {
        let Some(item) = r.study.materials().get(source - 1) else {
            m.label("未找到该来源");
            return;
        };
        m.button(
            &format!("[{source}]"),
            short(&item.title, 32),
            format!("版本 {}", item.version),
            cmd(A::Go(Section::Original(id, source - 1))),
        );
        m.explain(
            "只列出明确标有此编号的回答行。未标出的内容也可能引用了相同材料。",
            Tone::Subtle,
        );
    }
    let most = if source == 0 {
        1
    } else {
        (0..cols.len())
            .map(|i| {
                r.study
                    .citation_index(i)
                    .iter()
                    .filter(|v| v.number == source)
                    .count()
            })
            .max()
            .unwrap_or(0)
    };
    let start = paging(m, most, page, 3);
    for (i, col) in cols.iter().enumerate() {
        m.line();
        m.status(
            format!(
                "{}  {} · {}",
                i + 1,
                short(&sender(col), 32),
                col.state().label()
            ),
            label(col.state()),
        );
        m.label(format!("{} · {}", delivery(col), usage(col)));
        if let Some(error) = col.error() {
            m.explain(short(error, 200), Tone::Warn);
        }
        if !col.state().is_terminal() {
            m.key("停止本项", out(O::Stop(id, i)));
        } else if col.state() != AiState::Completed {
            m.key(
                if col.uncertain() {
                    "已核对服务方，预览重试"
                } else {
                    "预览重试本项"
                },
                out(O::Retry(id, i, col.uncertain())),
            );
        }
        if source == 0 {
            if !col.text().is_empty() {
                m.paragraph(short(col.text(), 360));
            }
            if col.state() == AiState::Completed
                && let Some(earlier) = cols[..i]
                    .iter()
                    .position(|v| v.state() == AiState::Completed && v.text() == col.text())
            {
                m.label(format!("与回答 {} 逐字相同", earlier + 1));
            }
        } else {
            let mut lines = col.text().lines().enumerate().peekable();
            let refs = r.study.citation_index(i);
            let mut visible = 0;
            for (j, cite) in refs
                .iter()
                .enumerate()
                .filter(|(_, v)| v.number == source)
                .skip(start)
                .take(3)
            {
                while lines.peek().is_some_and(|(n, _)| *n < cite.conclusion_line) {
                    lines.next();
                }
                if let Some((_, line)) = lines.peek() {
                    m.paragraph(short(line, 380));
                    visible += 1;
                }
                m.button(
                    "›",
                    format!(
                        "第 {} 行 · {}",
                        cite.conclusion_line + 1,
                        location(cite.location)
                    ),
                    verdict(
                        r.verdicts
                            .get(&(i, j))
                            .copied()
                            .unwrap_or(Verdict::Unverified),
                    ),
                    cmd(A::Go(Section::Evidence(id, i, j))),
                );
            }
            if visible == 0 && col.state().is_terminal() {
                m.label(if start == 0 {
                    "未标明这份来源"
                } else {
                    "本页没有更多引文"
                });
            }
        }
        if col.state().is_terminal() {
            m.label(verdict_counts(r, i, source));
        }
        let refs = r.study.citation_index(i);
        let mut actions = vec![("原始回答".into(), cmd(A::Go(Section::Answer(id, i))), false)];
        if !refs.is_empty() {
            actions.push((
                format!("核对 {} 条引文", refs.len()),
                cmd(A::Go(Section::Citations(id, i))),
                false,
            ));
        }
        m.chips(actions, 2);
    }
}

// Keep page boundaries independent of message arrivals. Appending a
// streamed token never shifts the contents of earlier pages. A cut inside
// a UTF-8 scalar leaves it entirely on the following page.
const WINDOW: usize = 384;
fn fragment(text: &str, page: usize) -> &str {
    let from = page.saturating_mul(WINDOW).min(text.len());
    let to = from.saturating_add(WINDOW).min(text.len());
    &text[text.floor_char_boundary(from)..text.floor_char_boundary(to)]
}
fn related(r: &Run, column: usize, source: usize) -> Vec<(usize, usize)> {
    let mut previous = None;
    r.study
        .citation_index(column)
        .iter()
        .enumerate()
        .filter_map(|(index, cite)| {
            if cite.number != source || previous == Some(cite.conclusion_line) {
                return None;
            }
            previous = Some(cite.conclusion_line);
            Some((index, cite.conclusion_line))
        })
        .collect()
}

pub(super) fn parallel(
    m: &mut Panel,
    r: &Run,
    source: usize,
    [left, right]: [usize; 2],
    page: usize,
) {
    let id = r.study.id();
    let cols = r.study.columns();
    m.title = "并排核对".into();
    if left == right
        || left >= cols.len()
        || right >= cols.len()
        || source > r.study.materials().len()
    {
        m.status("原回答或来源已变化，请返回重新选择", Tone::Warn);
        return;
    }
    let display = |side: usize, pick: usize| {
        let mut pair = [left, right];
        if pair[1 - side] == pick {
            pair.swap(0, 1)
        } else {
            pair[side] = pick
        }
        cmd(A::Go(Section::Parallel(id, source, pair)))
    };
    if cols.len() > 2 {
        for (side, name) in ["左列", "右列"].into_iter().enumerate() {
            m.section(name);
            m.chips(
                cols.iter()
                    .enumerate()
                    .map(|(i, col)| {
                        (
                            format!("{}  {}", i + 1, short(&sender(col), 12)),
                            display(side, i),
                            [left, right][side] == i,
                        )
                    })
                    .collect(),
                2,
            );
        }
    } else {
        m.key("交换左右", display(0, right));
    }
    let selected = [left, right];
    let mut rows: Vec<Vec<String>> = vec![
        selected
            .map(|i| format!("{}  {}", i + 1, short(&sender(&cols[i]), 40)))
            .into(),
        selected
            .map(|i| format!("{} · {}", cols[i].state().label(), delivery(&cols[i])))
            .into(),
    ];
    let mut sources = Vec::new();
    if source == 0 {
        let bytes = cols[left].text().len().max(cols[right].text().len());
        let page = paging(m, bytes, page, WINDOW) / WINDOW;
        let row = selected.map(|i| {
            let v = fragment(cols[i].text(), page);
            if v.is_empty() {
                if page > 0 {
                    "本项无后续内容".to_owned()
                } else {
                    "此项暂无正文".to_owned()
                }
            } else {
                v.to_owned()
            }
        });
        rows.push(row.into());
    } else {
        let item = &r.study.materials()[source - 1];
        m.button(
            &format!("[{source}]"),
            short(&item.title, 28),
            format!("版本 {}", item.version),
            cmd(A::Go(Section::Original(id, source - 1))),
        );
        let citations = selected.map(|i| related(r, i, source));
        let total = citations[0].len().max(citations[1].len());
        let at = paging(m, total, page, 1);
        m.label("各自按引用顺序列出，不推断两句含义相同");
        let row = [0usize, 1].map(|side| {
            let i = selected[side];
            let Some(&(index, line)) = citations[side].get(at) else {
                return "此项没有对应引文".to_string();
            };
            let v = cols[i].text().lines().nth(line).unwrap_or_default();
            let state = verdict(
                r.verdicts
                    .get(&(i, index))
                    .copied()
                    .unwrap_or(Verdict::Unverified),
            );
            sources.push((
                format!("回答 {} · 原句", i + 1),
                cmd(A::Go(Section::Evidence(id, i, index))),
                false,
            ));
            format!("第 {} 行 · {}　{}", line + 1, state, short(v, 210))
        });
        rows.push(row.into());
    }
    // Table mode treats content as literal text, with no links or Markdown.
    rows.push(selected.map(|i| usage(&cols[i])).into());
    m.table(&rows);
    if !sources.is_empty() {
        m.chips(sources, 2)
    }
    m.chips(
        selected
            .map(|i| {
                (
                    format!("回答 {} · 全文", i + 1),
                    cmd(A::Go(Section::Answer(id, i))),
                    false,
                )
            })
            .into(),
        2,
    );
    for i in selected {
        if !cols[i].state().is_terminal() {
            m.key(&format!("停止回答 {}", i + 1), out(O::Stop(id, i)))
        }
    }
    m.explain(
        "仅在本机并排查看，段落换行已合并。完整排版与错误详情见各自原回答。",
        Tone::Subtle,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parallel_utf8_pages_do_not_drop_or_duplicate_a_character() {
        let text = "甲乙丙🥇ef".repeat(410);
        let pages = text.len().div_ceil(WINDOW);
        let whole = (0..pages).map(|i| fragment(&text, i)).collect::<String>();
        assert_eq!(whole, text);
        assert_eq!(fragment(&text, usize::MAX), "");
        assert_eq!(
            fragment(&text[..text.floor_char_boundary(WINDOW + 12)], 0),
            fragment(&text, 0)
        );
    }
    #[test]
    fn totals_do_not_treat_missing_usage_as_zero_or_wrap_overflow() {
        assert_eq!(total([None, None].into_iter()), "未知");
        assert_eq!(
            total([Some(0), None, Some(2)].into_iter()),
            "已知 2，1 项未知"
        );
        assert_eq!(
            total([Some(u64::MAX), Some(1)].into_iter()),
            "18446744073709551616"
        );
    }
}
