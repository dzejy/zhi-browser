//! Reports stay in the captured project. Even a follow-up to a completed
//! answer gets a new, frozen preview and the original remaining budget.
use super::*;
use zhi_intelligence::{Column, Location, Verdict};
mod compare;
mod export;
mod ground;
mod portable;
mod render;
pub(super) use export::Proof;
pub(super) use ground::Check as TextCheck;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Pdf,
    Workbook,
    Html,
    Markdown,
    References,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OutputAction {
    Page(usize),
    Plain(bool),
    Copy(Id, usize),
    CopyReport(Id),
    PrepareFile(Id, FileKind),
    PickFile(Id, Id),
    WriteFile(Id, Id),
    Literal(Id, usize),
    Cited(Id, usize, usize),
    Note(Id, usize),
    Save(Id),
    Reuse(Id, u64),
    Discard(Id),
    Stop(Id, usize),
    Retry(Id, usize, bool),
    Include(Id, usize),
    Source(Id, u64),
    Recipient(Id, Id),
    Follow(Id, RoundKind),
    Judge(Id, usize, usize, Verdict),
    Brief(Id),
    Preview(Id),
    CopyBrief(Id, bool),
    Export(Id),
}
use OutputAction as O;
fn out(a: O) -> Intent {
    cmd(A::Result(a))
}
pub(super) fn label(state: AiState) -> Tone {
    match state {
        AiState::Completed => Tone::Good,
        AiState::Failed => Tone::Bad,
        AiState::Paused | AiState::Cancelled => Tone::Warn,
        _ => Tone::Accent,
    }
}
fn sender(col: &Column) -> String {
    format!("{} · {}", col.connection.name, col.connection.model)
}
fn delivery(col: &Column) -> &'static str {
    match col.event.as_ref().map(|e| e.delivery) {
        Some(Delivery::Acknowledged) => "已收到服务响应",
        Some(Delivery::NotSent) => "未发送",
        Some(Delivery::Uncertain) => "可能已发送",
        None if col.local_error.is_some() => "未发送",
        None => "未收到回执",
    }
}
fn usage(col: &Column) -> String {
    let fmt = |n: Option<u64>| n.map_or_else(|| "未知".to_string(), |n| n.to_string());
    let Some(e) = col.event.as_ref() else {
        return "用量未知".into();
    };
    format!(
        "输入 {} · 输出 {} 令牌 · {} ms",
        fmt(e.usage.input),
        fmt(e.usage.output),
        e.elapsed_ms
    )
}
fn location(l: Location) -> &'static str {
    match l {
        Location::UnknownSource => "没有这份来源",
        Location::SourceOnly => "仅指向来源",
        Location::MissingExcerpt => "未找到原句",
        Location::Ambiguous => "多处相符",
        Location::Exact => "原句唯一匹配",
    }
}
fn verdict(v: Verdict) -> &'static str {
    match v {
        Verdict::Unverified => "待核对",
        Verdict::Supported => "已证实",
        Verdict::Disputed => "有疑点",
        Verdict::Insufficient => "无法核实",
    }
}
fn copy(cx: &mut Cx, s: String) {
    cx.write_to_clipboard(gpui::ClipboardItem::new_string(s));
}
fn toggle<T: Copy + Eq + std::hash::Hash>(set: &mut HashSet<T>, id: T) {
    if !set.remove(&id) {
        set.insert(id);
    }
}
impl Run {
    fn cited_source(
        &self,
        i: usize,
        reference: usize,
    ) -> Option<(usize, &zhi_intelligence::Material)> {
        let cite = self.study.citation_index(i).get(reference)?;
        let index = cite.number.checked_sub(1)?;
        let source = self.study.materials().get(index)?;
        if source.id != cite.source? || source.version != cite.version? {
            return None;
        }
        Some((index, source))
    }

    fn text_check(&self, i: usize) -> Option<TextCheck> {
        let column = self.col(i).ok()?;
        if self.translation.is_some()
            || column.state() != AiState::Completed
            || !self.study.citation_index(i).is_empty()
        {
            return None;
        }
        *self.text_checks.get(i)?.get_or_init(|| {
            ground::locate(
                column.text(),
                self.study
                    .materials()
                    .iter()
                    .enumerate()
                    .filter(|(_, v)| v.kind != Kind::Image)
                    .map(|(n, v)| (n, v.body.as_str())),
            )
        })
    }
    fn col(&self, i: usize) -> Fallible<&Column> {
        self.study
            .columns()
            .get(i)
            .ok_or_else(|| "未找到原始回答".into())
    }
    fn translation_pair(&self, col: &Column) -> Option<String> {
        let b = self
            .translation
            .as_ref()
            .filter(|_| col.state() == AiState::Completed)?;
        let values = b.scan.values(col.text()).ok()?;
        Some(
            b.scan
                .segments()
                .iter()
                .zip(values)
                .map(|(s, (_, text))| format!("原文  {}\n\n译文  {}", s.text, text))
                .collect::<Vec<_>>()
                .join("\n\n"),
        )
    }
    fn report(&self, only: Option<usize>) -> Fallible<String> {
        use std::fmt::Write as _;
        if let Some(i) = only {
            self.col(i)?;
        }
        let mut text = format!(
            "# {}\n\n任务 {} · 原始问题\n\n{}\n",
            self.title,
            self.study.id(),
            self.study.question()
        );
        for (i, col) in self
            .study
            .columns()
            .iter()
            .enumerate()
            .filter(|(i, _)| only.is_none_or(|j| j == *i))
        {
            let paired = self.translation_pair(col);
            let _ = writeln!(
                text,
                "\n## {} · {}\n\n{} · {}\n\n{}\n",
                sender(col),
                col.state().label(),
                delivery(col),
                usage(col),
                paired.as_deref().unwrap_or_else(|| col.text())
            );
            if let Some(err) = col.error() {
                let _ = writeln!(text, "处理提示  {err}");
            }
            if let Some(check) = self.text_check(i) {
                let _ = writeln!(text, "- 本机复核  {}", check.label());
            }
            for (at, cite) in self.study.citation_index(i).iter().enumerate() {
                let check = verdict(
                    self.verdicts
                        .get(&(i, at))
                        .copied()
                        .unwrap_or(Verdict::Unverified),
                );
                let _ = writeln!(
                    text,
                    "- 结论第 {} 行 [{}] · {} · {}",
                    cite.conclusion_line + 1,
                    cite.number,
                    location(cite.location),
                    check
                );
            }
            if let Some(e) = &col.event {
                for url in &e.citations {
                    let _ = writeln!(text, "- 服务提供的出处  {url}");
                }
            }
        }
        if !self.study.materials().is_empty() {
            text.push_str("\n## 本轮来源\n");
            for (i, v) in self.study.materials().iter().enumerate() {
                let _ = writeln!(
                    text,
                    "\n[{}] {} · {} · 版本 {}  {}\n",
                    i + 1,
                    v.title,
                    v.kind.label(),
                    v.version,
                    v.url
                );
                if v.kind == Kind::Image {
                    text.push_str("图像未写入报告。\n");
                } else {
                    text.push_str(&v.body);
                    text.push('\n');
                }
            }
        }
        if text.len() > 4 * 1024 * 1024 {
            return Err("这份报告超过 4 MiB，请分项保存".into());
        }
        Ok(text)
    }
}
impl Core {
    pub(super) fn lab_study_event(&mut self, e: AiEvent) {
        let mut accepted = None;
        for r in &mut self.lab.history {
            if !r.study.accept(&e) {
                continue;
            }
            r.finished = r.study.done();
            accepted = Some(r.study.id());
            if r.finished {
                let count = r
                    .study
                    .columns()
                    .iter()
                    .filter(|v| v.state() == AiState::Completed)
                    .count();
                let all = r.study.columns().len();
                let k = r.key;
                self.lab.msg(
                    k,
                    format!("本轮完成 {count} / {all} 份回答，请核对原始结果"),
                    if count == all { Tone::Good } else { Tone::Warn },
                );
            }
            break;
        }
        if let Some(id) = accepted {
            self.lab_checkpoint(id);
        }
    }
}
impl Shell {
    pub(super) fn lab_cancel(&mut self, c: &mut Core, k: Key, id: Id) -> Fallible {
        if let Some(r) = c
            .lab
            .history
            .iter()
            .find(|r| r.key.scope() == k.scope() && r.study.id() == id)
        {
            for i in 0..r.study.columns().len() {
                r.study.cancel(&mut c.research, i);
            }
        } else if c
            .lab
            .discovery
            .get(&id)
            .is_some_and(|d| scope(d.target) == k.scope())
            || c.lab
                .tests
                .get(&id)
                .is_some_and(|d| scope(d.target) == k.scope())
        {
            c.research.cancel(id);
        } else if matches!(c.lab.storage.get(&id),Some(Persistence::Check(p))if p.key.scope()==k.scope())
        {
            if let Some(Persistence::Check(p)) = c.lab.storage.remove(&id) {
                p.release(c)
            }
        } else {
            return Err("该任务已经结束或不在当前项目".into());
        }
        c.lab.msg(k, "已请求停止，已发内容可能产生费用", Tone::Warn);
        Ok(())
    }
    pub(super) fn lab_stop_project(&mut self, c: &mut Core, k: Key) {
        // Stop even a purpose-only question with no attached document. A
        // second window must not confirm a pre-existing model preview later.
        let s = k.scope();
        c.lab.indexes.retain(|_, v| v.key.scope() != s);
        let stop = c.ticket();
        c.lab.cancelled_barrier.insert(s, stop);
        let mut discard = Vec::new();
        c.lab.provisional.retain(|(key, _), budget| {
            if key.scope() == s {
                discard.push(*budget);
                false
            } else {
                true
            }
        });
        for id in discard {
            c.research.stop_budget(id);
        }
        let mut obsolete = Vec::new();
        c.lab.files.retain(|(key, _)| {
            if key.scope() == s {
                obsolete.push(*key);
                false
            } else {
                true
            }
        });
        // A redaction already in progress should still replace the original.
        let drafts = &c.lab.drafts;
        c.lab.images.retain(|(key, id), _| {
            if key.scope() == s
                && !drafts
                    .get(key)
                    .is_some_and(|d| d.papers.iter().any(|p| p.item.id == *id))
            {
                obsolete.push(*key);
                false
            } else {
                true
            }
        });
        for key in obsolete {
            if let Some(d) = c.lab.drafts.get_mut(&key) {
                d.pending = d.pending.saturating_sub(1);
            }
        }
        c.lab.storage.retain(|_, v| {
            !matches!(v,Persistence::Acquire(key,_,mode)
            if key.scope()==s&&*mode!=memory::Acquire::Pin)
        });
        let reads = c
            .lab
            .captures
            .iter()
            .map(|(id, g)| (*id, g))
            .chain(c.lab.queued.iter().map(|(id, g)| (*id, g)))
            .filter_map(|(id, g)| (g.key.scope() == k.scope()).then_some(id))
            .collect::<Vec<_>>();
        for id in reads {
            let _ = c.lab_cancel_read(k.scope(), id);
        }
        for r in c.lab.history.iter().filter(|r| r.key.scope() == k.scope()) {
            c.research.stop_budget(r.study.budget());
        }
        let ids = c
            .lab
            .discovery
            .iter()
            .filter(|(_, d)| scope(d.target) == k.scope())
            .map(|(&id, _)| id)
            .chain(
                c.lab
                    .tests
                    .iter()
                    .filter(|(_, t)| scope(t.target) == k.scope())
                    .map(|(&id, _)| id),
            )
            .chain(
                c.lab
                    .storage
                    .iter()
                    .filter(|(_, p)| matches!(p,Persistence::Check(v) if v.key.scope()==k.scope()))
                    .map(|(&id, _)| id),
            )
            .collect::<Vec<_>>();
        for id in ids {
            let _ = self.lab_cancel(c, k, id);
        }
        if let Some(p) = self.lab_ui.confirm.take() {
            p.release(c)
        }
        c.lab.msg(
            k,
            "已结束本区研究授权。已发请求和本地保存的记录请分别核对",
            Tone::Warn,
        );
    }
    fn lab_save_report(&mut self, c: &mut Core, k: Key, id: Id, only: Option<usize>) -> Fallible {
        let r = c.lab.run(k, id)?;
        if !r.finished && only.is_none() {
            return Err("请等待本轮结束，或先保存单项结果".into());
        }
        if let Some(i) = only
            && !r.col(i)?.state().is_terminal()
        {
            return Err("仍在接收这份回答".into());
        }
        let row = Record {
            scope: k.scope(),
            kind: if only.is_some() {
                RecordKind::Note
            } else {
                RecordKind::Task
            },
            title: short(&r.title, 64),
            body: r.report(only)?,
            tab: r.key.target.tab,
            document: r.key.target.document,
            ..Default::default()
        };
        let stamps = r.stamps.clone();
        let origins = r.origins.clone();
        let key = StudySave {
            study: id,
            column: only,
        };
        local::save_record(c, k, row, Some(key), stamps, origins)
    }
    fn lab_result_selection(&mut self, id: Id) {
        if self.lab_ui.result_id != Some(id) {
            self.lab_ui.result_id = Some(id);
            self.lab_ui.selected_answers.clear();
            self.lab_ui.selected_sources.clear();
            self.lab_ui.selected_destinations.clear();
        }
    }
    pub(super) fn lab_result_action(
        &mut self,
        c: &mut Core,
        k: Key,
        a: O,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        match a {
            O::Page(n) => {
                self.lab_ui.output_page = n;
                if let Some(layer) = self.lab_scroll() {
                    layer.scroll = 0.;
                }
            }
            O::Plain(raw) => self.lab_ui.plain_output = raw,
            O::Copy(id, i) => {
                copy(cx, c.lab.run(k, id)?.col(i)?.text().to_string());
                self.say("已复制回答");
            }
            O::CopyReport(id) => {
                copy(cx, c.lab.run(k, id)?.report(None)?);
                self.say("已复制本轮报告");
            }
            O::PrepareFile(id, kind) => self.lab_prepare_file(c, k, id, kind, w, cx)?,
            O::PickFile(id, token) => self.lab_pick_file(c, k, id, token, w, cx)?,
            O::WriteFile(id, token) => self.lab_write_file(c, k, id, token, cx)?,
            O::Literal(id, column) => {
                let Some(TextCheck::Literal { index, at, .. }) =
                    c.lab.run(k, id)?.text_check(column)
                else {
                    return Err("找不到唯一原句，请手动核对".into());
                };
                self.lab_go(Section::Original(id, index));
                self.lab_ui.output_page = at / compose::TEXT_PAGE_SIZE;
            }
            O::Cited(id, column, at) => {
                if self.lab_ui.section != Section::Evidence(id, column, at) {
                    return Err("请先打开这条引文".into());
                }
                let run = c.lab.run(k, id)?;
                let (index, source) = run.cited_source(column, at).ok_or("引文来源已变化")?;
                let citation = &run.study.citation_index(column)[at];
                let page = citation
                    .start
                    .and_then(|n| source.body.get(..n))
                    .map_or(0, |prefix| prefix.chars().count() / compose::TEXT_PAGE_SIZE);
                self.lab_go(Section::Original(id, index));
                self.lab_ui.output_page = page;
            }
            O::Save(id) => self.lab_save_report(c, k, id, None)?,
            O::Reuse(id, version) => {
                let row = c
                    .lab
                    .saved
                    .get(&k.scope())
                    .and_then(|v| {
                        v.iter().find(|r| {
                            r.id == id
                                && r.version == version
                                && r.kind == RecordKind::Task
                                && r.scope == k.scope()
                                && !r.private
                                && !r.excluded
                        })
                    })
                    .ok_or("原报告已变化，请重新查找")?;
                if self.lab_ui.section != Section::Saved(id) {
                    return Err("请先查看报告正文".into());
                }
                c.lab_acquire(k, memory::pin(row), memory::Acquire::Record)?;
                self.lab_reset(Section::Home);
            }
            O::Note(id, i) => self.lab_save_report(c, k, id, Some(i))?,
            O::Discard(id) => {
                let r = c.lab.run(k, id)?;
                if !r.finished || r.saved.is_none() {
                    return Err("请先完成并保存本轮".into());
                }
                let budget = r.study.budget();
                c.lab.history.retain(|r| r.study.id() != id);
                if !c.lab.history.iter().any(|r| r.study.budget() == budget) {
                    c.research.stop_budget(budget)
                }
                self.lab_reset(Section::Tasks);
            }
            O::Stop(id, i) => {
                let r = c.lab.run(k, id)?;
                r.col(i)?;
                r.study.cancel(&mut c.research, i);
                c.lab.msg(k, "正在停止选中的回答", Tone::Warn);
            }
            O::Retry(id, i, checked) => {
                let r = c.lab.run(k, id)?;
                let translation = r.translation.clone();
                let destination = r.destination;
                if translation.as_ref().is_some_and(|b| !b.applicable(c, k)) {
                    return Err("原翻译段落已过期，请回到原页重新选择".into());
                }
                let plan = r.study.retry(&mut c.research, i, checked)?;
                let stamps = r.stamps.clone();
                let p = Prepared {
                    id: c.ticket(),
                    key: k,
                    plan: Plan::Round(plan),
                    stamps,
                    budget: None,
                    action_name: "重新尝试".into(),
                    translation,
                    destination,
                };
                self.lab_preview(c, p);
            }
            O::Include(id, i) => {
                if c.lab.run(k, id)?.col(i)?.state() != AiState::Completed {
                    return Err("只能选择完成的回答".into());
                }
                self.lab_result_selection(id);
                toggle(&mut self.lab_ui.selected_answers, i);
            }
            O::Source(id, source) => {
                if !c
                    .lab
                    .run(k, id)?
                    .study
                    .materials()
                    .iter()
                    .any(|m| m.id == source)
                {
                    return Err("本轮没有这份来源".into());
                }
                self.lab_result_selection(id);
                toggle(&mut self.lab_ui.selected_sources, source);
            }
            O::Recipient(id, recipient) => {
                c.lab.run(k, id)?;
                c.lab_provider(recipient)?.validate(false)?;
                self.lab_result_selection(id);
                toggle(&mut self.lab_ui.selected_destinations, recipient);
            }
            O::Follow(id, kind) => {
                self.lab_result_selection(id);
                let r = c.lab.run(k, id)?;
                let recipients =
                    c.b.providers
                        .iter()
                        .filter(|p| self.lab_ui.selected_destinations.contains(&p.config.id))
                        .map(|p| Ok((p.config.clone(), c.lab_route(r.study.target(), &p.config)?)))
                        .collect::<Fallible<Vec<_>>>()?;
                if recipients.len() != self.lab_ui.selected_destinations.len()
                    || recipients.is_empty()
                {
                    return Err("请明确选择本轮接收方".into());
                }
                let mut selected = self
                    .lab_ui
                    .selected_answers
                    .iter()
                    .copied()
                    .collect::<Vec<_>>();
                selected.sort_unstable();
                let materials = r
                    .study
                    .materials()
                    .iter()
                    .filter(|v| self.lab_ui.selected_sources.contains(&v.id))
                    .map(|v| v.id)
                    .collect::<Vec<_>>();
                let text = self.text(Field::Lab(25), cx);
                let (title, base) = match kind {
                    RoundKind::Review => (
                        "交叉复核",
                        "逐项检查所选回答中的依据、错误和不确定性，对无法核对的内容保留疑问。",
                    ),
                    RoundKind::Synthesis => (
                        "汇总",
                        "比较相同与分歧之处，区分有证据、存疑和无法核实的结论。",
                    ),
                    RoundKind::Branch => ("追问", ""),
                    _ => return Err("不支持这种派生任务".into()),
                };
                let prompt = format!("{base}\n{text}");
                let plan = r.study.follow_up(
                    &mut c.research,
                    kind,
                    prompt.trim(),
                    &selected,
                    &materials,
                    &recipients,
                )?;
                let stamps = r.stamps.clone();
                let p = Prepared {
                    id: c.ticket(),
                    key: k,
                    plan: Plan::Round(plan),
                    stamps,
                    budget: None,
                    action_name: title.into(),
                    translation: None,
                    destination: Destination::Conversation,
                };
                self.lab_preview(c, p);
            }
            O::Judge(id, i, at, v) => {
                let r = c
                    .lab
                    .history
                    .iter_mut()
                    .find(|r| r.study.id() == id && r.key.scope() == k.scope())
                    .ok_or("该任务已关闭")?;
                if !r.col(i)?.state().is_terminal() || r.study.citation_index(i).get(at).is_none() {
                    return Err("请等待回答完成后再核对引文".into());
                }
                r.verdicts.insert((i, at), v);
                r.saved = None;
                c.lab.msg(k, "已标注，保存报告后可跨重启查看", Tone::Good);
            }
            O::Brief(id) => {
                let r = c.lab.run(k, id)?;
                self.set(Field::Lab(6), short(&r.title, 90), w, cx);
                for i in [17, 18, 19, 26, 27] {
                    self.set(Field::Lab(i), "", w, cx);
                }
                self.lab_ui.brief = None;
                self.lab_go(Section::Brief(id));
            }
            O::Preview(id) => {
                let r = c.lab.run(k, id)?;
                let space = c.b.space(k.target.workspace).ok_or("项目已关闭")?;
                let total = r.study.columns().len();
                let done = r
                    .study
                    .columns()
                    .iter()
                    .filter(|v| v.state() == AiState::Completed)
                    .count();
                let uncertain = r.study.columns().iter().filter(|v| v.uncertain()).count();
                let brief = Handoff::new(id, &space.name, self.text(Field::Lab(6), cx))
                    .progress(if r.finished {
                        "本轮结束"
                    } else {
                        "仍在处理，以下为中间进度"
                    })
                    .completed(format!(
                        "使用 {} 份资料，完成 {done} / {total} 份回答，{} 份未完成，{uncertain} 份回执待核对",
                        r.study.materials().len(), total.saturating_sub(done)
                    ))
                    .conclusion(self.text(Field::Lab(26), cx))
                    .uncertain(self.text(Field::Lab(27), cx))
                    .evidence(self.text(Field::Lab(19), cx))
                    .blockers(self.text(Field::Lab(18), cx))
                    .artifacts(r.saved.map_or_else(
                        || "尚未保存报告".to_string(),
                        |v| format!("本项目任务记录 {v}"),
                    ))
                    .next_step(self.text(Field::Lab(17), cx))
                    .delivery("仅限本地，未向 Hermes 发送");
                brief.markdown()?;
                self.lab_ui.brief = Some((id, brief));
            }
            O::CopyBrief(id, _) | O::Export(id) => {
                c.lab.run(k, id)?;
                let (_, brief) = self
                    .lab_ui
                    .brief
                    .as_ref()
                    .filter(|(i, _)| *i == id)
                    .ok_or("请先生成交接预览")?;
                if let O::CopyBrief(_, json) = a {
                    copy(
                        cx,
                        if json {
                            brief.json()?
                        } else {
                            brief.markdown()?
                        },
                    );
                    self.say("已复制预览版本");
                } else {
                    export::handoff(c, k, id, brief.clone())?;
                }
            }
        }
        Ok(())
    }
}

fn original(m: &mut Panel, r: &Run, index: usize, page: usize) {
    let Some(v) = r.study.materials().get(index) else {
        m.status("没有这份来源", Tone::Warn);
        return;
    };
    m.section(format!("[{}] {}", index + 1, short(&v.title, 36)));
    m.label(format!(
        "{} · 版本 {} · 文档 {}",
        v.kind.label(),
        v.version,
        v.target.document
    ));
    if !v.url.is_empty() {
        m.paragraph(&v.url)
    }
    if v.truncated {
        m.status("此版本只包含当时已提交的片段", Tone::Warn)
    }
    if let Some(pic) = r.images.get(&v.id) {
        m.image(pic.raster.clone(), pic.aspect, 304.);
    } else if v.kind != Kind::Image {
        compose::pages(m, &v.body, page, |n| out(O::Page(n)))
    }
}
impl Shell {
    pub(super) fn lab_output(&self, c: &Core, k: Key, page: Section, m: &mut Panel, _cx: &Cx) {
        let id = match page {
            Section::Saved(id) => {
                let Some(row) = c
                    .lab
                    .saved
                    .get(&k.scope())
                    .and_then(|v| v.iter().find(|v| v.id == id))
                else {
                    m.status("本项目中找不到此报告", Tone::Warn);
                    return;
                };
                m.section(short(&row.title, 36));
                m.label(format!("存档版本 {} · 只读", row.version));
                m.explain(
                    "加入当前草稿时包含此版本中已保存的回答和引文。不会恢复旧授权或自动发出请求。",
                    Tone::Subtle,
                );
                m.key("把这个版本加入当前草稿", out(O::Reuse(id, row.version)));
                compose::pages(m, &row.body, self.lab_ui.output_page, |n| out(O::Page(n)));
                return;
            }
            Section::Evidence(id, ..)
            | Section::Compare(id, ..)
            | Section::Parallel(id, ..)
            | Section::Citations(id, ..)
            | Section::Generated(id, _)
            | Section::Original(id, ..)
            | Section::Publish(id)
            | Section::Answer(id, _)
            | Section::Brief(id) => id,
            _ => return,
        };
        let Ok(r) = c.lab.run(k, id) else {
            m.status("此任务已离开本机暂存", Tone::Warn);
            m.key("查找存档", cmd(A::Go(Section::Tasks)));
            return;
        };
        match page {
            Section::Publish(_) => self.lab_publish_panel(c, r, m),
            Section::Compare(_, source) => compare::answers(m, r, source, self.lab_ui.output_page),
            Section::Parallel(_, source, pair) => {
                compare::parallel(m, r, source, pair, self.lab_ui.output_page)
            }
            Section::Citations(_, i) => compare::references(m, r, i, self.lab_ui.output_page),
            Section::Generated(_, only) => {
                if !r.finished {
                    m.status("仍在接收本轮回答", Tone::Subtle);
                    return;
                }
                m.section(if only.is_some() {
                    "本地笔记草稿"
                } else {
                    "本地报告草稿"
                });
                match r.report(only) {
                    Ok(text) => {
                        compose::pages(m, &text, self.lab_ui.output_page, |n| out(O::Page(n)));
                        if let Some(i) = only {
                            m.key("保存到项目笔记", out(O::Note(id, i)));
                        } else {
                            m.key("保存到任务存档", out(O::Save(id)));
                        }
                    }
                    Err(e) => m.explain(e, Tone::Warn),
                }
            }
            Section::Answer(_, i) => {
                let Ok(col) = r.col(i) else {
                    m.status("原回答已移除", Tone::Warn);
                    return;
                };
                let current = self.lab_ui.result_id == Some(id);
                m.section(short(&r.title, 36));
                if r.study.columns().len() > 1 {
                    m.key("本地对比回答和分歧", cmd(A::Go(Section::Compare(id, 0))));
                    m.chips(
                        r.study
                            .columns()
                            .iter()
                            .enumerate()
                            .map(|(j, v)| {
                                (
                                    format!(
                                        "{} · {}",
                                        short(&v.connection.name, 10),
                                        v.state().label()
                                    ),
                                    cmd(A::Go(Section::Answer(id, j))),
                                    i == j,
                                )
                            })
                            .collect(),
                        2,
                    );
                }
                m.status(
                    format!("{}   {}", col.state().label(), short(&sender(col), 32)),
                    label(col.state()),
                );
                m.label(format!("{} · {}", delivery(col), usage(col)));
                if let Some(error) = col.error() {
                    m.explain(short(error, 256), Tone::Bad);
                }
                if col.uncertain() {
                    m.explain(
                        "服务可能已处理请求。核对服务侧用量和结果后，再决定是否重新提交。",
                        Tone::Warn,
                    )
                }
                if !col.state().is_terminal() {
                    m.keys([
                        ("停止本项", out(O::Stop(id, i)), false),
                        control("停止整轮", A::Cancel(id), false),
                    ]);
                } else if col.state() != AiState::Completed {
                    m.key(
                        if col.uncertain() {
                            "已核对，预览再次发送"
                        } else {
                            "预览重试"
                        },
                        out(O::Retry(id, i, col.uncertain())),
                    );
                }
                if let Some(batch) = &r.translation {
                    self.lab_translate_result(c, k, r, batch, m);
                    return;
                }
                if r.finished {
                    match r.destination {
                        Destination::NoteDraft => {
                            m.key("核对笔记草稿", cmd(A::Go(Section::Generated(id, Some(i)))))
                        }
                        Destination::ReportDraft => {
                            m.key("核对报告草稿", cmd(A::Go(Section::Generated(id, None))))
                        }
                        Destination::Conversation => {}
                    }
                }
                if !col.text().is_empty() {
                    let text = compose::page_text(m, col.text(), self.lab_ui.output_page, |n| {
                        out(O::Page(n))
                    });
                    // Formatting never replaces the source used for copying,
                    // handoff, citation review, saving, retries or follow-ups.
                    if self.lab_ui.plain_output {
                        m.key("按 Markdown 显示", out(O::Plain(false)));
                        m.paragraph(text);
                    } else {
                        m.key("查看原始回答", out(O::Plain(true)));
                        m.markdown(text);
                    }
                    if let Some(check) = r.text_check(i) {
                        if matches!(check, TextCheck::Literal { .. }) {
                            m.explain(check.label(), Tone::Subtle);
                            m.key("查看匹配的原文", out(O::Literal(id, i)));
                        } else {
                            m.explain(check.label(), Tone::Warn);
                        }
                    }
                    if col.state().is_terminal() {
                        m.keys([
                            ("复制回答", out(O::Copy(id, i)), false),
                            ("保存笔记", out(O::Note(id, i)), false),
                        ]);
                    }
                }
                if r.finished {
                    m.keys([
                        ("复制报告", out(O::CopyReport(id)), false),
                        ("保存整轮", out(O::Save(id)), r.saved.is_some()),
                        ("交接", out(O::Brief(id)), false),
                    ]);
                    m.key(
                        "另存报告或引用清单",
                        out(O::PrepareFile(id, FileKind::Html)),
                    );
                }
                let cites = r.study.citation_index(i);
                if !cites.is_empty() {
                    m.section("引文核对");
                    for (j, cite) in cites.iter().take(8).enumerate() {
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
                            cmd(A::Go(Section::Evidence(id, i, j))),
                        );
                    }
                    if cites.len() > 8 {
                        m.key(
                            &format!("查看这份回答的全部 {} 条引文", cites.len()),
                            cmd(A::Go(Section::Citations(id, i))),
                        );
                    }
                }
                if let Some(e) = &col.event
                    && !e.citations.is_empty()
                {
                    m.section("服务商返回的出处 · 待核实");
                    for url in &e.citations {
                        m.paragraph(url)
                    }
                }
                m.section("实际问题与来源");
                m.paragraph(r.study.question());
                for (j, v) in r.study.materials().iter().enumerate() {
                    m.button(
                        &format!("[{}]", j + 1),
                        short(&v.title, 36),
                        format!("版本 {}", v.version),
                        cmd(A::Go(Section::Original(id, j))),
                    );
                }
                m.section(format!(
                    "追问与复核 · 余 {} 次请求",
                    c.research.remaining(r.study.budget())
                ));
                m.explain(
                    "只带走勾选的回答和资料。不同模型意见相同也需要核对原文。",
                    Tone::Subtle,
                );
                for (j, v) in r
                    .study
                    .columns()
                    .iter()
                    .enumerate()
                    .filter(|(_, v)| v.state() == AiState::Completed)
                {
                    m.toggle(
                        &format!("回答 {} · {}", j + 1, short(&sender(v), 26)),
                        current && self.lab_ui.selected_answers.contains(&j),
                        out(O::Include(id, j)),
                    );
                }
                for (j, v) in r.study.materials().iter().enumerate() {
                    m.toggle(
                        &format!("来源 {} · {}", j + 1, short(&v.title, 28)),
                        current && self.lab_ui.selected_sources.contains(&v.id),
                        out(O::Source(id, v.id)),
                    );
                }
                m.section("指定接收方");
                for cfg in c.b.providers.iter().map(|p| &p.config) {
                    m.toggle(
                        &short(&format!("{} · {}", cfg.name, cfg.model), 32),
                        current && self.lab_ui.selected_destinations.contains(&cfg.id),
                        out(O::Recipient(id, cfg.id)),
                    );
                }
                m.input(Field::Lab(25));
                m.keys([
                    ("追问", out(O::Follow(id, RoundKind::Branch)), false),
                    ("互审", out(O::Follow(id, RoundKind::Review)), false),
                    ("指定汇总", out(O::Follow(id, RoundKind::Synthesis)), false),
                ]);
                if let Some(parent) = r.study.parent() {
                    m.key("查看上一轮", cmd(A::Go(Section::Answer(parent, 0))));
                }
                if r.saved.is_some() {
                    m.key("仅清理本轮暂存", out(O::Discard(id)))
                }
                m.keys([
                    control("回到问题", A::Overview, false),
                    control("任务中心", A::Go(Section::Tasks), false),
                ]);
            }
            Section::Evidence(_, i, at) => {
                let cites = r.study.citation_index(i);
                let Some(cite) = cites.get(at) else {
                    m.status("没有这条引文", Tone::Warn);
                    return;
                };
                m.section(format!(
                    "结论第 {} 行 · {}",
                    cite.conclusion_line + 1,
                    location(cite.location)
                ));
                if let Ok(col) = r.col(i)
                    && let Some(line) = col.text().lines().nth(cite.conclusion_line)
                {
                    m.paragraph(short(line, 800));
                }
                if let Some((_, v)) = r.cited_source(i, at) {
                    m.section(format!("[{}] {}", cite.number, short(&v.title, 30)));
                    if let (Some(n), Some(first), Some(last)) =
                        (cite.source_line, cite.start, cite.end)
                        && let Some((before, quoted, after)) = ground::context(&v.body, first, last)
                    {
                        m.label(format!("版本 {} · 第 {} 行 · 匹配原文", v.version, n + 1));
                        if !before.trim().is_empty() {
                            m.explain(before, Tone::Subtle);
                        }
                        if let Some((end, _)) = quoted.char_indices().nth(1600) {
                            m.explain(&quoted[..end], Tone::Accent);
                            m.label("仅显示匹配片段前 1600 字，可查看完整资料");
                        } else {
                            m.explain(quoted, Tone::Accent);
                        }
                        if !after.trim().is_empty() {
                            m.explain(after, Tone::Subtle);
                        }
                    }
                    m.key("查看原始资料", out(O::Cited(id, i, at)));
                }
                m.explain(
                    "匹配只能说明文字是否存在。请核对上下文后标注这条结论。",
                    Tone::Subtle,
                );
                let selected = r
                    .verdicts
                    .get(&(i, at))
                    .copied()
                    .unwrap_or(Verdict::Unverified);
                m.chips(
                    [
                        Verdict::Supported,
                        Verdict::Disputed,
                        Verdict::Insufficient,
                        Verdict::Unverified,
                    ]
                    .into_iter()
                    .map(|v| {
                        (
                            verdict(v).into(),
                            out(O::Judge(id, i, at, v)),
                            v == selected,
                        )
                    })
                    .collect(),
                    2,
                );
            }
            Section::Original(_, index) => original(m, r, index, self.lab_ui.output_page),
            Section::Brief(_) => {
                m.section("Hermes 本地交接");
                m.explain(
                    "填入精简结论、证据和未决项。不会自动附加整页、对话、凭据或截图。",
                    Tone::Subtle,
                );
                for f in [6, 26, 19, 27, 18, 17] {
                    m.input(Field::Lab(f));
                }
                m.action("生成或更新预览", out(O::Preview(id)));
                if let Some((_, brief)) = self.lab_ui.brief.as_ref().filter(|(task, _)| *task == id)
                {
                    if let Ok(s) = brief.markdown() {
                        if self.lab_ui.plain_output {
                            m.key("按 Markdown 显示简报", out(O::Plain(false)));
                            m.paragraph(s)
                        } else {
                            m.key("查看简报原文", out(O::Plain(true)));
                            m.markdown(s)
                        }
                    }
                    m.explain(
                        "复制与保存仅使用上方预览版本。改动字段后请先更新。",
                        Tone::Subtle,
                    );
                    m.keys([
                        ("复制 Markdown", out(O::CopyBrief(id, false)), false),
                        ("复制 JSON", out(O::CopyBrief(id, true)), false),
                    ]);
                    m.key("在本机保存两份文件", out(O::Export(id)));
                }
            }
            _ => {}
        }
    }
}
