//! A study is one reviewed dispatch round, never a queue with implicit
//! retries. A follow-up gets its own preview, inherits every relevant
//! revocation dependency, and charges the original attempt budget.
use super::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RoundKind {
    Analysis,
    Review,
    Synthesis,
    Retry,
    Branch,
}

pub struct RoundPreview {
    requests: Vec<Preview>,
    budget: u64,
    kind: RoundKind,
    parent: Option<u64>,
}
impl RoundPreview {
    pub fn previews(&self) -> &[Preview] {
        &self.requests
    }
    pub fn kind(&self) -> RoundKind {
        self.kind
    }
    pub fn parent(&self) -> Option<u64> {
        self.parent
    }
    pub fn budget(&self) -> u64 {
        self.budget
    }
    pub fn summary(&self) -> String {
        let title = match self.kind {
            RoundKind::Analysis if self.requests.len() > 1 => "并行比较",
            RoundKind::Analysis => "研究",
            RoundKind::Review => "交叉复核",
            RoundKind::Synthesis => "指定模型汇总",
            RoundKind::Retry => "重新尝试",
            RoundKind::Branch => "另开会话",
        };
        let selected = self.requests[0]
            .materials()
            .iter()
            .filter(|m| m.kind == Kind::Answer)
            .map(|m| m.title.as_str())
            .collect::<Vec<_>>();
        let sharing = if selected.is_empty() {
            String::new()
        } else {
            format!("\n包含已选回答 · {}", selected.join("、"))
        };
        let services = self
            .requests
            .iter()
            .map(Preview::summary)
            .collect::<Vec<_>>()
            .join("\n\n");
        format!(
            "{title} · 共 {} 次请求{sharing}\n\n{services}",
            self.requests.len()
        )
    }
}

pub struct Column {
    pub connection: Connection,
    pub route: Route,
    pub request: Option<u64>,
    pub event: Option<AiEvent>,
    /// Failure before dispatch has no upstream request id.
    pub local_error: Option<String>,
    epochs: Vec<(Scope, u64)>,
    // A terminal column cannot accept later events. Parse its references
    // once, even if a panel redraws for another streaming model.
    references: std::sync::OnceLock<Vec<CitationCheck>>,
}

impl Column {
    pub fn state(&self) -> AiState {
        if self.local_error.is_some() {
            AiState::Failed
        } else {
            self.event.as_ref().map_or(AiState::Queued, |e| e.state)
        }
    }
    pub fn error(&self) -> Option<&str> {
        self.local_error
            .as_deref()
            .or_else(|| self.event.as_ref()?.error.as_deref())
    }
    pub fn text(&self) -> &str {
        self.event.as_ref().map_or("", |e| e.text.as_str())
    }
    pub fn uncertain(&self) -> bool {
        self.event
            .as_ref()
            .is_some_and(|e| e.state.is_terminal() && e.delivery == Delivery::Uncertain)
    }
}
pub struct Study {
    id: u64,
    owner: u128,
    parent: Option<u64>,
    target: Target,
    budget: u64,
    kind: RoundKind,
    question: String,
    translation: bool,
    structured: bool,
    search: bool,
    materials: Vec<Material>,
    columns: Vec<Column>,
}

impl Research {
    /// Multiple prevalidated action previews, sharing one exact set of
    /// sources and one prompt. Re-truncate every recipient to the shortest
    /// approved prefix. Never broaden an individual scope.
    pub fn action_round(
        &self,
        mut requests: Vec<Preview>,
        budget: u64,
    ) -> Result<RoundPreview, String> {
        if requests.is_empty()
            || requests.len() > MAX_JOBS
            || self.remaining(budget) < requests.len()
        {
            return Err("收件方数量超过预算或并发限制".into());
        }
        let mut selected = BTreeSet::new();
        let first = &requests[0];
        let mut cuts = first
            .materials
            .iter()
            .map(|m| m.body.len())
            .collect::<Vec<_>>();
        for p in &requests {
            if Some(p.owner) != self.owner
                || p.discovery
                || p.target != first.target
                || p.question != first.question
                || p.structured != first.structured
                || p.search != first.search
                || p.translation != first.translation
                || p.budget.is_some_and(|previous| previous != budget)
                || !selected.insert((p.connection.id, &p.connection.model))
                || p.materials.len() != cuts.len()
            {
                return Err("动作、接收方或资料范围不一致".into());
            }
            for ((m, orig), cut) in p.materials.iter().zip(&first.materials).zip(&mut cuts) {
                if m.id != orig.id
                    || m.version != orig.version
                    || m.target != orig.target
                    || m.title != orig.title
                    || m.kind != orig.kind
                    || m.url != orig.url
                    || m.image_bytes() != orig.image_bytes()
                    || !(m.body.starts_with(&orig.body) || orig.body.starts_with(&m.body))
                {
                    return Err("同批资料版本不一致".into());
                }
                *cut = (*cut).min(m.body.len());
            }
        }
        for p in &mut requests {
            for (m, &cut) in p.materials.iter_mut().zip(&cuts) {
                if m.body.len() > cut {
                    m.body.truncate(cut);
                    m.truncated = true
                }
            }
            p.budget = Some(budget);
        }
        Ok(RoundPreview {
            requests,
            budget,
            kind: RoundKind::Analysis,
            parent: None,
        })
    }
    /// Wrap a reviewed action (including optional verified native search or
    /// JSON output) in the same task model as a parallel study.
    pub fn single_round(&self, preview: Preview, budget: u64) -> Result<RoundPreview, String> {
        if preview.discovery
            || self.owner != Some(preview.owner)
            || self.remaining(budget) == 0
            || preview.budget.is_some_and(|previous| previous != budget)
        {
            return Err("预览来源或预算无效，请重新预览".into());
        }
        Ok(RoundPreview {
            requests: vec![preview.with_budget(budget)],
            budget,
            kind: RoundKind::Analysis,
            parent: None,
        })
    }
    /// Material is truncated once to the smallest selected input allowance.
    /// This prevents one reader silently receiving a different excerpt.
    pub fn round(
        &mut self,
        target: Target,
        question: &str,
        items: &[Material],
        recipients: &[(Connection, Route)],
        budget: u64,
    ) -> Result<RoundPreview, String> {
        if recipients.is_empty() || recipients.len() > MAX_JOBS {
            return Err("请为本轮选择一至六个模型".into());
        }
        if recipients.len() > self.remaining(budget) {
            return Err("本轮超过剩余请求数，未发送".into());
        }
        let mut seen = BTreeSet::new();
        if !recipients
            .iter()
            .all(|(c, _)| seen.insert((c.id, c.model.as_str())))
        {
            return Err("同一连接的同一模型只能选择一次".into());
        }
        let (smallest, r) = recipients.iter().min_by_key(|(c, _)| c.max_chars).unwrap();
        let shared = freeze(smallest, target, r, question, items)?;
        let mut requests = Vec::with_capacity(recipients.len());
        for (c, r) in recipients {
            requests.push(
                self.preview(c, target, r, question, &shared)?
                    .with_budget(budget),
            );
        }
        Ok(RoundPreview {
            requests,
            budget,
            kind: RoundKind::Analysis,
            parent: None,
        })
    }

    /// Supply the current, independently looked up settings. Validate the
    /// entire plan before the first dispatch, then validate every submission.
    pub fn start_round(
        &mut self,
        plan: RoundPreview,
        current: &[(Connection, Route, Option<&Credential>)],
    ) -> Result<Study, String> {
        if current.len() != plan.requests.len()
            || current.len() + self.jobs.len() > MAX_JOBS
            || self.remaining(plan.budget) < current.len()
        {
            return Err("连接、可用并发或预算已改变，本轮未发送".into());
        }
        for (p, (c, r, key)) in plan.requests.iter().zip(current) {
            drop(self.preflight(p, c, r, *key)?);
        }
        let first = &plan.requests[0];
        let mut study = Study {
            id: self.allocate()?,
            owner: first.owner,
            parent: plan.parent,
            target: first.target(),
            budget: plan.budget,
            kind: plan.kind,
            question: first.question.clone(),
            translation: first.translation,
            structured: first.structured,
            search: first.search,
            materials: first.materials.clone(),
            columns: Vec::with_capacity(current.len()),
        };
        for (p, (c, r, key)) in plan.requests.into_iter().zip(current) {
            let mut col = Column {
                connection: c.clone(),
                route: r.clone(),
                request: None,
                event: None,
                local_error: None,
                epochs: p.epochs.clone(),
                references: std::sync::OnceLock::new(),
            };
            match self.send(p, c, r, *key) {
                Ok(id) => col.request = Some(id),
                Err(err) => col.local_error = Some(err),
            }
            study.columns.push(col);
        }
        Ok(study)
    }
}

impl Study {
    pub fn id(&self) -> u64 {
        self.id
    }
    pub fn parent(&self) -> Option<u64> {
        self.parent
    }
    pub fn target(&self) -> Target {
        self.target
    }
    pub fn budget(&self) -> u64 {
        self.budget
    }
    pub fn kind(&self) -> RoundKind {
        self.kind
    }
    pub fn question(&self) -> &str {
        &self.question
    }
    pub fn columns(&self) -> &[Column] {
        &self.columns
    }
    pub fn materials(&self) -> &[Material] {
        &self.materials
    }
    pub fn done(&self) -> bool {
        self.columns.iter().all(|c| c.state().is_terminal())
    }
    /// Feed from the browser's central event pump even with the panel closed.
    pub fn accept(&mut self, e: &AiEvent) -> bool {
        if e.target != self.target || e.discovery {
            return false;
        }
        let Some(c) = self
            .columns
            .iter_mut()
            .find(|c| c.request == Some(e.id) && c.connection.id == e.connection)
        else {
            return false;
        };
        if c.state().is_terminal()
            || c.event
                .as_ref()
                .is_some_and(|old| old.elapsed_ms > e.elapsed_ms)
        {
            return false;
        }
        c.event = Some(e.clone());
        true
    }
    pub fn cancel(&self, ai: &mut Research, index: usize) {
        if ai.owner == Some(self.owner)
            && let Some(id) = self.columns.get(index).and_then(|c| c.request)
        {
            ai.cancel(id);
        }
    }
    fn inherit(&self, ai: &Research, c: &Column, plan: &mut RoundPreview) -> Result<(), String> {
        if ai.owner != Some(self.owner)
            || c.epochs
                .iter()
                .any(|(k, v)| ai.epochs.get(k).copied().unwrap_or(0) != *v)
        {
            return Err("原任务、账号或依赖资料已撤销，不能再派生任务".into());
        }
        for p in &mut plan.requests {
            if c.connection.local_only
                && (!p.connection.local_only
                    || !p.connection.is_local()
                    || p.route != Route::Direct)
            {
                return Err("原任务限本机，不能改投外部服务".into());
            }
            for entry in &c.epochs {
                if !p.epochs.contains(entry) {
                    p.epochs.push(*entry);
                }
            }
        }
        plan.parent = Some(self.id);
        Ok(())
    }

    /// Explicitly select exactly which answers and original source items are
    /// to be included. Column indices are zero-based. Source ids are durable.
    pub fn follow_up(
        &self,
        ai: &mut Research,
        kind: RoundKind,
        question: &str,
        columns: &[usize],
        sources: &[u64],
        recipients: &[(Connection, Route)],
    ) -> Result<RoundPreview, String> {
        if !matches!(
            kind,
            RoundKind::Review | RoundKind::Synthesis | RoundKind::Branch
        ) || kind == RoundKind::Synthesis && recipients.len() != 1
            || kind != RoundKind::Branch && columns.is_empty()
        {
            return Err("复核须指定已完成的回答，汇总另须指定一个模型".into());
        }
        if sources.len() + columns.len() > 30 {
            return Err("本轮至多 30 项，含已选回答".into());
        }
        let mut items = Vec::with_capacity(sources.len() + columns.len());
        for id in sources {
            items.push(
                self.materials
                    .iter()
                    .find(|m| m.id == *id)
                    .ok_or("没有这份原始材料")?
                    .clone(),
            );
        }
        for index in columns {
            let col = self.columns.get(*index).ok_or("回答不存在")?;
            if col.state() != AiState::Completed {
                return Err("只可分享已成功完成且明确选择的回答".into());
            }
            let label = format!(
                "{} / {} · 原始回答",
                col.connection.name, col.connection.model
            );
            let id = col.request.ok_or("没有可核对的请求编号")?;
            items.push(
                Material::text(id, self.target, &label, "", col.text())
                    .kind(Kind::Answer)
                    .version(id),
            );
        }
        let mut plan = ai.round(self.target, question, &items, recipients, self.budget)?;
        // Even a change of recipient with no quoted answer must not launder
        // revoked or local-only input through a new conversation.
        if columns.is_empty() {
            for col in &self.columns {
                self.inherit(ai, col, &mut plan)?;
            }
        } else {
            for i in columns {
                self.inherit(ai, &self.columns[*i], &mut plan)?;
            }
        }
        plan.kind = kind;
        Ok(plan)
    }

    pub fn retry(
        &self,
        ai: &mut Research,
        index: usize,
        checked_unknown_outcome: bool,
    ) -> Result<RoundPreview, String> {
        let col = self.columns.get(index).ok_or("回答不存在")?;
        if !matches!(
            col.state(),
            AiState::Failed | AiState::Paused | AiState::Cancelled
        ) {
            return Err("只能重试失败、取消或待核对的请求".into());
        }
        if col.uncertain() && !checked_unknown_outcome {
            return Err("上次请求可能已经计费，请先核对再决定是否重发".into());
        }
        let destinations = [(col.connection.clone(), col.route.clone())];
        let mut plan = ai.round(
            self.target,
            &self.question,
            &self.materials,
            &destinations,
            self.budget,
        )?;
        self.inherit(ai, col, &mut plan)?;
        if let Some(p) = plan.requests.first_mut() {
            p.translation = self.translation;
            p.structured = self.structured;
            p.search = self.search;
        }
        plan.kind = RoundKind::Retry;
        Ok(plan)
    }

    /// Parse numbered references from an answer. A number alone identifies
    /// an input, never proves that a claim is supported by the text.
    pub fn citations(&self, index: usize) -> Vec<CitationCheck> {
        let Some(col) = self.columns.get(index) else {
            return vec![];
        };
        if col.state().is_terminal() {
            return self.citation_index(index).to_vec();
        }
        self.parse_citations(col)
    }
    pub fn citation_index(&self, index: usize) -> &[CitationCheck] {
        let Some(col) = self.columns.get(index).filter(|c| c.state().is_terminal()) else {
            return &[];
        };
        col.references
            .get_or_init(|| self.parse_citations(col))
            .as_slice()
    }
    fn parse_citations(&self, col: &Column) -> Vec<CitationCheck> {
        let mut matches = vec![];
        static CITATION: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
            regex::Regex::new(r"(?:\[([0-9]{1,4})\]|【([0-9]{1,4})】)").unwrap()
        });
        for (line_num, line) in col.text().lines().enumerate() {
            for cap in CITATION.captures_iter(line) {
                if matches.len() >= 512 {
                    return matches;
                }
                let index = cap
                    .get(1)
                    .or_else(|| cap.get(2))
                    .and_then(|m| m.as_str().parse().ok())
                    .unwrap_or(0);
                let before = &line[..cap.get(0).unwrap().start()];
                let fragment = quoted_text(before).unwrap_or("");
                let mut check = locate(&self.materials, index, fragment);
                check.conclusion_line = line_num;
                matches.push(check);
            }
        }
        matches
    }
}

// Only an adjacent, delimited quotation can establish an exact match. A
// page number after prose is useful, but has no located excerpt by itself.
fn quoted_text(before: &str) -> Option<&str> {
    let text = before.trim_end();
    let text = text
        .strip_suffix(['。', '.', '!', '！', '?', '？'])
        .unwrap_or(text)
        .trim_end();
    let (left, right) = match text.chars().next_back()? {
        '”' => ('“', '”'),
        '」' => ('「', '」'),
        '』' => ('『', '』'),
        '"' => ('"', '"'),
        _ => return None,
    };
    let (prefix, quotation) = text.strip_suffix(right)?.rsplit_once(left)?;
    if prefix.ends_with('\\') || quotation.ends_with('\\') || quotation.contains(right) {
        return None;
    }
    Some(quotation)
}

/// The presence of a match and a human's assessment are independent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Location {
    UnknownSource,
    SourceOnly,
    MissingExcerpt,
    Ambiguous,
    Exact,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Verdict {
    Unverified,
    Supported,
    Disputed,
    Insufficient,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CitationCheck {
    pub number: usize,
    pub source: Option<u64>,
    pub version: Option<u64>,
    pub conclusion_line: usize,
    pub source_line: Option<usize>,
    pub start: Option<usize>,
    pub end: Option<usize>,
    pub location: Location,
    pub verdict: Verdict,
}

/// Locate against the actual excerpt visible in the preview, with half-open
/// UTF-8 byte offsets compatible with the project's stored source passages.
pub fn locate(materials: &[Material], number: usize, quote: &str) -> CitationCheck {
    let mut result = CitationCheck {
        number,
        source: None,
        version: None,
        conclusion_line: 0,
        source_line: None,
        start: None,
        end: None,
        location: Location::UnknownSource,
        verdict: Verdict::Unverified,
    };
    let Some(m) = number.checked_sub(1).and_then(|i| materials.get(i)) else {
        return result;
    };
    result.source = Some(m.id);
    result.version = Some(m.version);
    if quote.trim().is_empty() || m.kind == Kind::Image {
        result.location = Location::SourceOnly;
        return result;
    }
    let Some(start) = m.body.find(quote) else {
        result.location = Location::MissingExcerpt;
        return result;
    };
    let next = start + quote.chars().next().unwrap().len_utf8();
    if m.body[next..].contains(quote) {
        result.location = Location::Ambiguous;
        return result;
    }
    result.source_line = Some(m.body[..start].bytes().filter(|b| *b == b'\n').count());
    result.start = Some(start);
    result.end = Some(start + quote.len());
    result.location = Location::Exact;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evidence_requires_an_adjacent_unmodified_quotation() {
        for text in [
            "书名“青黛书舍”  ",
            "「青黛书舍」。",
            "『青黛书舍』 ！ ",
            "\"青黛书舍\".",
        ] {
            assert_eq!(quoted_text(text), Some("青黛书舍"));
        }
        assert_eq!(quoted_text("“原文一”[1] “ 原文二 ”"), Some(" 原文二 "));
        for text in [
            "书名为青黛书舍",
            "“前面”另有结论",
            "「误配”",
            "语言\"未闭合",
            "“甲”乙”",
            "开头\\\"后半\"",
        ] {
            assert_eq!(quoted_text(text), None);
        }
    }
}
