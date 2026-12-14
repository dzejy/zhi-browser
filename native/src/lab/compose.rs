//! A draft receives only individually chosen material. Source collection
//! and approval are separate operations. Preview itself performs no I/O.
use super::*;
use services::{ProviderAction, service};
use zhi_intelligence::DataScope;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DraftAction {
    Grab(ReadMode),
    Toggle(Target, u64),
    Batch,
    RetryRead(Target, ReadMode, u64),
    DismissRead(Target, ReadMode),
    Record(Id, u64),
    Reference(Id, u64, RecordKind),
    Records(Option<RecordKind>),
    Remember(Id, u64, bool),
    Recall(Id, u64),
    File,
    Remove(Id),
    Page(usize),
    EditImage(Id, bool),
    CopyImage(Id, u64),
    SaveSelection(Id, u64),
    Template(Option<usize>),
    Customize(usize),
    SaveAction,
    Format(Output),
    Scope(DataScope),
    Destination(Destination),
    FixedModel(Option<Id>),
    Network,
    ContextMenu,
    Duplicate,
    SaveLocal,
    CopyLocal,
    Find,
    NewBranch,
}
use DraftAction as D;
fn draft(a: D) -> Intent {
    cmd(A::Draft(a))
}
fn field(i: u8) -> Field {
    Field::Lab(i)
}
fn mode_label(s: DataScope) -> &'static str {
    match s {
        DataScope::Question => "问题",
        DataScope::Selection => "选段",
        DataScope::Page => "本页",
        DataScope::Chosen => "所选资料",
        DataScope::Image => "截图",
    }
}
fn output_label(s: Output) -> &'static str {
    match s {
        Output::Paragraphs => "短段落",
        Output::List => "列表",
        Output::Table => "表格",
        Output::Json => "JSON",
    }
}
fn title(v: &Material) -> String {
    format!("{}  ·  {}", v.kind.label(), short(&v.title, 28))
}
pub(super) fn pages(m: &mut Panel, body: &str, at: usize, action: impl Fn(usize) -> Intent) {
    let page = page_text(m, body, at, action);
    m.paragraph(page);
}
pub(super) const TEXT_PAGE_SIZE: usize = 3000;
pub(super) fn page_text(
    m: &mut Panel,
    body: &str,
    at: usize,
    action: impl Fn(usize) -> Intent,
) -> String {
    const STEP: usize = TEXT_PAGE_SIZE;
    let count = body.chars().count();
    let size = count.div_ceil(STEP).max(1);
    let p = at.min(size - 1);
    if size > 1 {
        m.label(format!("正文  {} / {}  ·  共 {} 字", p + 1, size, count));
        m.keys([
            ("上一段", action(p.saturating_sub(1)), false),
            ("下一段", action((p + 1).min(size - 1)), false),
        ]);
    }
    body.chars().skip(p * STEP).take(STEP).collect::<String>()
}
fn local_text(d: &Draft) -> String {
    let mut text = String::from("# 所选研究资料\n");
    for (i, p) in d.papers.iter().enumerate() {
        let m = &p.item;
        text.push_str(&format!(
            "\n## [{}] {} · {}\n\n版本 {}  {}\n\n",
            i + 1,
            m.kind.label(),
            m.title,
            m.version,
            m.url
        ));
        if m.kind == Kind::Image {
            text.push_str("截图仅保存在草稿中，未复制图像。\n");
        } else {
            text.push_str(&m.body);
            text.push('\n');
        }
    }
    text
}
fn paper_id(c: &mut Core) -> Id {
    (1u64 << 62) | c.ticket()
}
impl Prepared {
    fn sites(&self, c: &Core) -> Fallible<HashSet<String>> {
        let live = match &self.plan {
            Plan::Round(round) => round.kind() == RoundKind::Analysis,
            Plan::Test(..) => true,
        };
        let mut sites = match &self.plan {
            Plan::Round(plan) if plan.parent().is_some() => {
                let id = plan.parent().ok_or("上一轮来源不可核对")?;
                // A summary of an answer can still quote a site omitted
                // from the new material set. Carry origin-only permissions
                // forward, even for cropped screenshots with no source URL.
                c.lab.run(self.key, id)?.origins.clone()
            }
            _ => HashSet::new(),
        };
        let mut remember = |url: &str| -> Fallible {
            let u = url::Url::parse(url).map_err(|_| "原站点无效")?;
            if !matches!(u.scheme(), "http" | "https")
                || !u.username().is_empty()
                || u.password().is_some()
            {
                return Err("当前网页无法核对站点授权".into());
            }
            sites.insert(format!("{}/", u.origin().ascii_serialization()));
            Ok(())
        };
        // A new analysis requires the selected pages to survive until the
        // approval boundary. A deliberate follow-up reuses the explicitly
        // accepted snapshot; it does not reopen or refresh a closed page.
        for url in self.stamps.iter().filter_map(|p| p.local_origin.as_deref()) {
            remember(url)?;
        }
        for item in self.previews().iter().flat_map(|p| p.materials()) {
            if c.b.tab(item.target.tab).is_some_and(|t| t.act.restricted) {
                return Err("本批包含受保护网页，未发送".into());
            }
            if scope(item.target) != self.key.scope() {
                return Err("有资料不属于当前工作区或身份".into());
            }
            if live
                && item.target.tab != 0
                && matches!(
                    item.kind,
                    Kind::Page | Kind::Selection | Kind::Table | Kind::Image
                )
            {
                c.lab_capture_revision(self.key, item.target)
                    .map_err(|_| "原页面已关闭、变化或被接管，请重新确认资料")?;
                let tab = c.b.resolve(item.target)?;
                remember(&tab.url)?;
            }
            if !item.url.is_empty() {
                remember(&item.url)?;
            }
        }
        Ok(sites)
    }
}
fn from_capture(g: &Grab, id: Id, v: &serde_json::Value) -> Fallible<Paper> {
    if g.mode != ReadMode::Selection
        && (v["sensitive"].as_bool() == Some(true) || v["login_required"].as_bool() == Some(true))
    {
        return Err("页面含敏感内容或登录提示。请单独选取需要的普通文字".into());
    }
    let cap =
        Capture::from_event(g.key.scope(), g.source.tab, g.source.document, v).map_err(err)?;
    let (kind, body) = match g.mode {
        ReadMode::Page => (Kind::Page, cap.text.clone()),
        ReadMode::Selection => (Kind::Selection, cap.selection.clone()),
        ReadMode::Tables => {
            if cap.tables.is_empty() {
                return Err("未找到可提取的网页表格".into());
            }
            let mut data = String::new();
            for i in 0..cap.tables.len().min(32) {
                data.push_str(&format!("表格 {}\n{}\n", i + 1, cap.csv(i).map_err(err)?));
            }
            (Kind::Table, data)
        }
        _ => return Err("图像需要另行预览".into()),
    };
    if body.trim().is_empty() {
        return Err(if kind == Kind::Selection {
            "未找到选段，请回到原页划词后再试"
        } else {
            "未找到可提取的正文"
        }
        .into());
    }
    let mut item = Material::text(id, g.source, &cap.title, &cap.url, &body).kind(kind);
    item.truncated = cap.truncated;
    Ok(Paper {
        item,
        thumbnail: None,
        stamp: None,
    })
}
impl Core {
    fn lab_capture_revision(&self, key: Key, t: Target) -> Fallible<u64> {
        let tab = self.b.resolve(t)?;
        if tab.act.restricted {
            return Err("受保护网页不能读取正文、选段或截图".into());
        }
        if tab.scope() != key.scope() || self.b.private(t.tab) || tab.internal() || t.document == 0
        {
            return Err("请在本区同一环境的普通网页上选择资料".into());
        }
        if self.control.active(t.tab) || tab.act.controlled {
            return Err("请先取回此页面，再读取资料".into());
        }
        if tab.act.loading || tab.act.life != crate::model::Life::Live || !tab.act.error.is_empty()
        {
            return Err("页面未就绪，请等待原页载入后重试".into());
        }
        Ok(self
            .b
            .env(t.environment)
            .filter(|e| e.ready())
            .ok_or("原线路尚未就绪")?
            .revision)
    }
    pub(super) fn lab_grab(&mut self, key: Key, t: Target, mode: ReadMode) -> Fallible {
        let route = self.lab_capture_revision(key, t)?;
        let draft = self.lab.draft(key);
        if draft.papers.len() + draft.pending >= 30 {
            return Err("每批至多 30 项，请先移除部分资料".into());
        }
        if mode == ReadMode::Screen && draft.papers.iter().any(|p| p.item.kind == Kind::Image) {
            return Err("当前草稿已有一张截图，请先移除".into());
        }
        if self
            .lab
            .captures
            .values()
            .chain(self.lab.queued.iter().map(|(_, g)| g))
            .any(|g| g.key == key && g.source == t && g.mode == mode)
        {
            return Err("这份资料正在采集".into());
        }
        if self.lab.queued.len() >= 90 {
            return Err("采集队列已满，请等待先前任务结束".into());
        }
        let id = self.ticket();
        self.lab.queued.push_back((
            id,
            Grab {
                key,
                source: t,
                route,
                mode,
                started: Instant::now(),
            },
        ));
        let draft = self.lab.draft(key);
        draft.pending += 1;
        draft
            .read_errors
            .retain(|r| r.grab.source != t || r.grab.mode != mode);
        self.lab_pump_reads();
        Ok(())
    }
    pub(super) fn lab_pump_reads(&mut self) {
        if !self.life.interactive() {
            return;
        }
        // A large selection must not occupy every page request slot. An
        // individual queued read cannot follow a subsequent navigation.
        while self.lab.captures.len() < 2 {
            let Some((id, mut g)) = self.lab.queued.pop_front() else {
                break;
            };
            if !self.lab.drafts.contains_key(&g.key) {
                continue;
            }
            if g.started.elapsed() > Duration::from_secs(90) {
                self.lab_read_error(g, "排队时间过长，请按需重试".into());
                continue;
            }
            let action = if g.mode == ReadMode::Screen {
                PageAction::Screenshot { full: false }
            } else {
                PageAction::Capture
            };
            let accepted = self.lab_capture_revision(g.key, g.source).and_then(|rev| {
                if rev != g.route {
                    return Err("线路已变化，请重新勾选页面".into());
                }
                self.page(g.key.window, g.source, action, Purpose::Lab(id), 0)
            });
            match accepted {
                Ok(_) => {
                    g.started = Instant::now();
                    self.lab.captures.insert(id, g);
                }
                Err(e) => self.lab_read_error(g, e),
            }
        }
    }
    pub(super) fn lab_read_error(&mut self, g: Grab, message: String) {
        if let Some(d) = self.lab.drafts.get_mut(&g.key) {
            d.read_errors
                .retain(|r| r.grab.source != g.source || r.grab.mode != g.mode);
            if d.read_errors.len() >= 30 {
                d.read_errors.pop_front();
            }
            d.read_errors.push_back(ReadError {
                grab: g,
                message: message.clone(),
            });
            self.lab_finish_grab(g.key, Err(message));
        }
    }
    pub(super) fn lab_cancel_read(&mut self, s: Scope, id: Id) -> Fallible {
        let g = if self
            .lab
            .captures
            .get(&id)
            .is_some_and(|g| g.key.scope() == s)
        {
            self.lab.captures.remove(&id)
        } else {
            self.lab
                .queued
                .iter()
                .position(|(ticket, g)| *ticket == id && g.key.scope() == s)
                .and_then(|index| self.lab.queued.remove(index))
                .map(|(_, g)| g)
        }
        .ok_or("这项采集已结束或不在本项目")?;
        self.lab_finish_grab(g.key, Err("已停止采集，迟到回执将丢弃".into()));
        Ok(())
    }
    pub(super) fn lab_complete_capture(
        &mut self,
        g: Grab,
        target: Target,
        r: Fallible<serde_json::Value>,
    ) {
        let k = g.key;
        let result = (|| -> Fallible<Option<Paper>> {
            if g.source != target || self.lab_capture_revision(k, target)? != g.route {
                return Err("原页面或身份已变化，未加入资料".into());
            }
            let v = r?;
            let id = paper_id(self);
            if g.mode == ReadMode::Screen {
                let png = v["png"].as_str().ok_or("截图未返回图像")?.to_owned();
                self.lab.images.insert((k, id), target.tab);
                let tx = self.lab.inbox.tx.clone();
                self.tasks.spawn_blocking(move || {
                    let _ = tx.send(Mail::Image(k, id, pictures::make_png(id, target, &png)));
                });
                Ok(None)
            } else {
                from_capture(&g, id, &v).map(Some)
            }
        })();
        match result {
            Ok(Some(p)) => self.lab_finish_grab(k, Ok(p)),
            Err(e) => self.lab_read_error(g, e),
            Ok(None) => {}
        }
    }
    pub(super) fn lab_attach(&mut self, k: Key, p: Paper) -> Fallible {
        if self
            .b
            .tab(p.item.target.tab)
            .is_some_and(|tab| tab.act.restricted)
        {
            return Err("网页进入受保护状态，未加入资料".into());
        }
        if self.b.scope_private(k.scope()) || scope(p.item.target) != k.scope() {
            return Err("原项目或身份已关闭".into());
        }
        let d = self.lab.draft(k);
        if d.papers.len() >= 30 {
            return Err("资料已达 30 项".into());
        }
        if d.papers.iter().any(|other| {
            p.item.id == other.item.id
                || (p.item.kind == Kind::Image && other.item.kind == Kind::Image)
                || (p.stamp.is_none()
                    && p.item.kind == other.item.kind
                    && p.item.target == other.item.target
                    && p.item.body == other.item.body)
        }) {
            return Err("这份资料已在本批中".into());
        }
        if d.papers.iter().map(|p| p.item.body.len()).sum::<usize>() + p.item.body.len()
            > 32 * 1024 * 1024
        {
            return Err("所选资料超过本批 32 MiB 限制".into());
        }
        d.papers.push(p);
        Ok(())
    }
    pub(super) fn lab_finish_grab(&mut self, k: Key, r: Fallible<Paper>) {
        if self.b.scope_private(k.scope()) {
            return;
        }
        let d = self.lab.draft(k);
        d.pending = d.pending.saturating_sub(1);
        let outcome = r.and_then(|p| self.lab_attach(k, p));
        if let Err(e) = outcome {
            self.lab.msg(k, e, Tone::Warn)
        } else if !self
            .lab
            .messages
            .get(&k)
            .is_some_and(|(_, t)| *t == Tone::Warn)
        {
            self.lab.msg(k, "已加入草稿，尚未发送", Tone::Good);
        }
        self.repaint();
    }
    fn lab_ready(&mut self, p: Prepared) -> Fallible<Option<Id>> {
        if !self.life.interactive() {
            return Err("任务已暂停，本次未发送".into());
        }
        let k = p.key;
        let origins = p.sites(self)?;
        if p.translation
            .as_ref()
            .is_some_and(|b| !b.applicable(self, k))
        {
            return Err("原页面或翻译段落已变化，请重新读取".into());
        }
        let images = pictures::reviewed(self, &p)?;
        if p.sources_changed(&self.lab) {
            return Err("资料已发生变更，请重新选择并预览".into());
        }
        if self.b.scope_private(k.scope()) {
            return Err("项目或授权已关闭".into());
        }
        // Look up every recipient again even for a saved, immutable preview.
        let mut list = Vec::new();
        for item in p.previews() {
            let c = self.lab_provider(item.connection().id)?.clone();
            let r = self.lab_route(k.target, &c)?;
            let key = self.lab_key(&c, &r)?;
            list.push((c, r, key));
        }
        match p.plan {
            Plan::Test(id, probe) => {
                let (c, r, key) = &list[0];
                let tabs = probe
                    .preview()
                    .materials()
                    .iter()
                    .map(|v| v.target.tab)
                    .filter(|v| *v != 0)
                    .collect();
                let pending = self.research.start_probe(*probe, c, r, key.as_ref())?;
                self.lab.tests.insert(
                    pending.request(),
                    TestRun {
                        provider: id,
                        tabs,
                        origins,
                        pending,
                        started: Instant::now(),
                        target: k.target,
                    },
                );
                self.lab.profiles.entry(id).or_default().status = "能力测试正在进行".into();
                Ok(None)
            }
            Plan::Round(plan) => {
                let mut source_tabs = match plan.parent() {
                    Some(id) => self.lab.run(k, id)?.source_tabs.clone(),
                    None => HashSet::new(),
                };
                source_tabs.extend(
                    plan.previews()
                        .iter()
                        .flat_map(|item| item.materials())
                        .map(|item| item.target.tab)
                        .filter(|id| *id != 0),
                );
                if let Some(batch) = &p.translation {
                    source_tabs.insert(batch.key.target.tab);
                }
                if self.lab.history.len() >= 64 {
                    let i = self
                        .lab
                        .history
                        .iter()
                        .rposition(|r| r.finished && r.saved.is_some())
                        .ok_or("本机暂存任务已满，请先保存并清理旧任务")?;
                    if let Some(old) = self.lab.history.remove(i) {
                        let budget = old.study.budget();
                        if !self.lab.history.iter().any(|r| r.study.budget() == budget) {
                            self.research.stop_budget(budget)
                        }
                    }
                }
                let current = list
                    .iter()
                    .map(|(c, r, key)| (c.clone(), r.clone(), key.as_ref()))
                    .collect::<Vec<_>>();
                let study = self.research.start_round(plan, &current)?;
                let id = study.id();
                let d = self.lab.draft(k);
                if p.translation.is_none() && study.kind() == RoundKind::Analysis {
                    d.last_run = Some(id);
                    d.recipients_locked = study
                        .columns()
                        .iter()
                        .map(|v| v.connection.clone())
                        .collect();
                }
                self.lab.history.push_front(Run {
                    key: k,
                    retained: Arc::new(()),
                    text_checks: (0..study.columns().len())
                        .map(|_| Default::default())
                        .collect(),
                    started: now(),
                    finished: study.done(),
                    study,
                    title: p.action_name,
                    stamps: p.stamps,
                    origins,
                    source_tabs,
                    saved: None,
                    images,
                    verdicts: HashMap::new(),
                    translation: p.translation,
                    translation_applied: false,
                    destination: p.destination,
                });
                self.lab_checkpoint(id);
                Ok(Some(id))
            }
        }
    }
}

impl Shell {
    pub fn lab_append_question(
        &mut self,
        c: &mut Core,
        target: Target,
        text: String,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let k = Key {
            window: self.id,
            target,
        };
        if c.b.scope_private(k.scope())
            || !self.permits_target(c, target)
            || self.lab_ui.key != Some(k)
            || self
                .visible_layer()
                .is_none_or(|l| l.target != target || l.what.tool() != Some(Tool::Ai))
        {
            return Err("原问题与研究窗口的目标不一致，请回到原网页".into());
        }
        if text.trim().is_empty() || text.len() > 65_536 || text.contains('\0') {
            return Err("问题为空或超出长度限制".into());
        }
        let composing = self
            .edits
            .get(&Field::Question)
            .is_some_and(|e| e.read(cx).composing());
        if self.lab_ui.confirm.is_some()
            || self.lab_ui.section != Section::Home
            || composing
            || !c.lab.draft(k).questions.is_empty()
        {
            if c.lab.draft(k).questions.len() >= 8 {
                return Err("还有未处理的问题，请先核对".into());
            }
            let id = c.ticket();
            c.lab.draft(k).questions.push_back((id, text));
            c.lab
                .msg(k, "已暂存新问题，当前内容和授权预览保持不变", Tone::Subtle);
            self.ui_dirty = true;
            c.repaint();
            cx.notify();
            return Ok(());
        }
        self.lab_write_question(c, k, &text, w, cx)
    }
    pub(super) fn lab_write_question(
        &mut self,
        c: &mut Core,
        k: Key,
        text: &str,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        if self
            .edits
            .get(&Field::Question)
            .is_some_and(|e| e.read(cx).composing())
        {
            return Err("请先结束输入法选词，问题已保留".into());
        }
        let prior = self.text(Field::Question, cx);
        let input = if prior.trim().is_empty() {
            text.to_owned()
        } else {
            format!("{prior}\n{text}")
        };
        if input.len() > 65_536 {
            return Err("合并后问题过长，请先整理旧稿".into());
        }
        c.lab.draft(k).text = input.clone();
        self.set(Field::Question, input, w, cx);
        self.focus_field(Field::Question, false, w, cx);
        self.ui_dirty = true;
        c.repaint();
        cx.notify();
        Ok(())
    }
    pub fn lab_screen_png(
        &mut self,
        c: &mut Core,
        target: Target,
        png: Arc<[u8]>,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let key = Key {
            window: self.id,
            target,
        };
        c.lab_capture_revision(key, target)?;
        if self.context_tab(&c.b).map(|t| t.target()) != Some(target) {
            return Err("原网页已变化，未加入截图".into());
        }
        if png.len() > 21 * 1024 * 1024 || !png.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Err("截图格式无效或文件过大".into());
        }
        if let Some(d) = c.lab.drafts.get(&key)
            && (d.pending > 0
                || d.papers.len() >= 30
                || d.papers.iter().any(|p| p.item.kind == Kind::Image))
        {
            return Err("请先检查当前草稿，等待资料处理完成并移除已有截图".into());
        }
        self.lab_quick(c, target, None, w, cx)?;
        self.lab_reset(Section::Home);
        let id = paper_id(c);
        let tx = c.lab.inbox.tx.clone();
        c.lab.images.insert((key, id), target.tab);
        c.lab.draft(key).pending += 1;
        c.lab
            .msg(key, "仅加入草稿，请复核实际像素和接收方", Tone::Subtle);
        c.tasks.spawn_blocking(move || {
            let _ = tx.send(Mail::Image(
                key,
                id,
                pictures::prepare_png(id, target, &png),
            ));
        });
        Ok(())
    }
    pub(super) fn lab_read_saved(&mut self, c: &mut Core, k: Key) -> Fallible {
        if c.b.scope_private(k.scope()) {
            return Ok(());
        }
        let id = c.ticket();
        let s = k.scope();
        c.store.run(k.window, id, move |db| {
            let rows = db.search(s, Some(RecordKind::Task), "", 40).map_err(err)?;
            Ok(Update::Lab(serde_json::to_value(rows).map_err(err)?))
        })?;
        c.lab.storage.insert(id, Persistence::Records(k));
        Ok(())
    }
    pub fn lab_storage(&mut self, c: &mut Core, response: &Response) -> bool {
        match &response.result {
            Ok(Update::Committed { record: r, .. }) if r.version > 1 => {
                c.research.revoke_source(r.id);
            }
            _ => {}
        }
        let Some(op) = c.lab.storage.remove(&response.op) else {
            return false;
        };
        let key = match &op {
            Persistence::Check(p) => p.key,
            Persistence::Save(k, _)
            | Persistence::Records(k)
            | Persistence::Acquire(k, ..)
            | Persistence::Publish(k, ..) => *k,
        };
        if response.window != key.window || self.id != key.window || c.b.scope_private(key.scope())
        {
            if let Persistence::Check(p) = op {
                p.release(c);
            }
            return true;
        }
        if !matches!(
            response.result,
            Ok(Update::Lab(_) | Update::Committed { .. }) | Err(_)
        ) {
            c.lab.storage.insert(response.op, op);
            return false;
        }
        match op {
            Persistence::Check(p) => {
                let k = p.key;
                let token = p.id;
                let budget = p.budget;
                let result = match &response.result {
                    Ok(Update::Lab(v)) if v["checked"] == token => c.lab_ready(*p),
                    Err(e) => Err(e.clone()),
                    _ => Err("资料版本回执不一致，本轮未发送".into()),
                };
                self.lab_after_submit(c, k, budget, result);
            }
            Persistence::Acquire(k, pin, mode) => c.lab_acquire_result(k, pin, mode, response),
            Persistence::Publish(k, id, permission) => {
                drop(permission);
                match &response.result {
                    Ok(Update::Lab(v)) if v["published"] == id && v["destination"].is_string() => {
                        let message = v["destination"].as_str().unwrap_or_default();
                        c.lab.msg(k, message, Tone::Good);
                    }
                    Err(e) => c.lab.msg(k, e, Tone::Bad),
                    _ => c
                        .lab
                        .msg(k, "未收到本次文件的完整回执，请核对保存位置", Tone::Warn),
                }
            }
            Persistence::Save(k, run) => match &response.result {
                Ok(Update::Committed { operation, record })
                    if record.scope == k.scope()
                        && *operation == response.op
                        && !record.private
                        && !record.excluded
                        && record.kind
                            == if StudySave::archive(run).is_some() {
                                RecordKind::Task
                            } else {
                                RecordKind::Note
                            } =>
                {
                    if let Some(r) = StudySave::archive(run).and_then(|id| {
                        c.lab
                            .history
                            .iter_mut()
                            .find(|r| r.study.id() == id && r.key.scope() == k.scope())
                    }) {
                        r.saved = Some(record.id);
                    }
                    c.lab.msg(
                        k,
                        if record.kind == RecordKind::Note {
                            "已保存笔记，可在资料详情另存为 Markdown".into()
                        } else {
                            format!("已保存到本项目 · {}", short(&record.title, 30))
                        },
                        Tone::Good,
                    );
                    if record.kind == RecordKind::Task {
                        let _ = self.lab_read_saved(c, k);
                    }
                }
                Err(e) => c.lab.msg(k, e, Tone::Bad),
                _ => c.lab.msg(k, "未能确认保存位置，请核对资料库", Tone::Warn),
            },
            Persistence::Records(k) => {
                if let Ok(Update::Lab(v)) = &response.result
                    && let Ok(rows) = serde_json::from_value::<Vec<Record>>(v.clone())
                    && !c.b.scope_private(k.scope())
                {
                    c.lab.saved.insert(
                        k.scope(),
                        rows.into_iter()
                            .filter(|r| {
                                r.scope == k.scope()
                                    && !r.private
                                    && !r.excluded
                                    && r.kind == RecordKind::Task
                            })
                            .collect(),
                    );
                }
            }
        }
        self.ui_dirty = true;
        c.repaint();
        true
    }
    pub(super) fn lab_preview(&mut self, c: &mut Core, p: Prepared) {
        if let Some(budget) = p.budget {
            c.lab.provisional.insert((p.key, p.id), budget);
        }
        if let Some(old) = self.lab_ui.confirm.replace(p) {
            old.release(c)
        }
        self.lab_go(Section::Review);
    }
    fn lab_after_submit(
        &mut self,
        c: &mut Core,
        k: Key,
        budget: Option<Id>,
        result: Fallible<Option<Id>>,
    ) {
        let live = self.lab_ui.key == Some(k)
            && self.lab_ui.section == Section::Review
            && self.lab_ui.confirm.is_none();
        match result {
            Ok(Some(id)) => {
                c.lab
                    .msg(k, "本轮已排入任务。关闭面板后继续处理", Tone::Accent);
                if live {
                    self.lab_reset(if c.lab.run(k, id).is_ok_and(|r| r.translation.is_some()) {
                        Section::Translate
                    } else {
                        Section::Home
                    });
                    self.lab_go(Section::Answer(id, 0));
                }
            }
            Ok(None) => {
                if live {
                    if let Some(position) = self.lab_ui.history.pop() {
                        self.lab_restore_position(position);
                    } else {
                        self.lab_reset(Section::Services);
                    }
                }
                c.lab.msg(k, "已发起独立能力测试", Tone::Accent);
            }
            Err(e) => {
                if let Some(id) = budget {
                    c.research.stop_budget(id)
                }
                c.lab.msg(k, e, Tone::Bad);
                if live {
                    self.lab_reset(Section::Home)
                }
            }
        }
    }
    pub(super) fn lab_submit(
        &mut self,
        c: &mut Core,
        k: Key,
        id: Id,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        if self.lab_ui.section != Section::Review
            || !self
                .lab_ui
                .confirm
                .as_ref()
                .is_some_and(|p| p.id == id && p.key == k)
        {
            return Err("预览已变更，本次未发送".into());
        }
        let p = self.lab_ui.confirm.take().ok_or("请先预览")?;
        c.lab.provisional.remove(&(p.key, p.id));
        if p.sources_changed(&c.lab) {
            p.release(c);
            self.lab_reset(Section::Home);
            return Err("本项目资料已更新，本次未发送".into());
        }
        let sites = match p.sites(c) {
            Ok(values) => values,
            Err(e) => {
                p.release(c);
                self.lab_reset(Section::Home);
                return Err(e);
            }
        };
        self.for_shell(w, cx);
        if p.stamps.is_empty() && sites.is_empty() {
            let budget = p.budget;
            let result = c.lab_ready(p);
            self.lab_after_submit(c, k, budget, result);
        } else {
            let stamps = p.stamps.clone();
            let op = c.ticket();
            let s = k.scope();
            if let Err(e) = c.store.run(k.window, op, move |db| {
                local::recheck(db, s, &stamps, &sites)?;
                Ok(Update::Lab(serde_json::json!({"checked":id})))
            }) {
                if let Some(budget) = p.budget {
                    c.lab.provisional.insert((p.key, p.id), budget);
                }
                self.lab_ui.confirm = Some(p);
                return Err(e);
            }
            c.lab.storage.insert(op, Persistence::Check(Box::new(p)));
            c.lab.msg(k, "正在复核资料版本和授权", Tone::Subtle);
        }
        Ok(())
    }
    fn lab_prepare(&mut self, c: &mut Core, k: Key, cx: &Cx) -> Fallible {
        if c.lab.acquiring(k) {
            return Err("仍在核对本机资料，请等待结果".into());
        }
        let query = self.text(Field::Question, cx);
        let attempts = number::<usize>(&self.text(field(15), cx), "本轮总请求数")?;
        let d = c.lab.draft(k);
        d.text = query.clone();
        if d.pending != 0 {
            return Err("资料还在采集中，请完成后再预览".into());
        }
        if d.recipients.is_empty() {
            return Err("请选择模型，或先做本地整理".into());
        }
        if d.recipients.len() > attempts {
            return Err("请求上限不足以覆盖所选模型".into());
        }
        let ids = d.recipients.clone();
        let action = d.action;
        let locked = d.recipients_locked.clone();
        let stamps = d
            .papers
            .iter()
            .filter_map(|p| p.stamp.clone())
            .collect::<Vec<_>>();
        let materials = d.papers.iter().map(|p| p.item.clone()).collect::<Vec<_>>();
        let recipients = ids
            .iter()
            .map(|id| {
                let cfg = c.lab_provider(*id)?.clone();
                cfg.validate(false)?;
                let route = c.lab_route(k.target, &cfg)?;
                Ok((cfg, route))
            })
            .collect::<Fallible<Vec<_>>>()?;
        if !locked.is_empty() && !recipients.iter().map(|(cfg, _)| cfg).eq(locked.iter()) {
            return Err("接收方已改变。请先选择另开会话，再预览实际带走的资料".into());
        }
        let template = action.and_then(|i| c.lab.config.actions.get(i)).cloned();
        let destination = template
            .as_ref()
            .map_or(Destination::Conversation, |t| t.destination);
        let name = template
            .as_ref()
            .map_or_else(|| short(&query, 45), |t| t.name.clone());
        let budget = c.research.budget(attempts)?;
        let plan = (|| -> Fallible<RoundPreview> {
            if let Some(a) = template {
                let mut previews = Vec::new();
                for (cfg, route) in &recipients {
                    let slot = c.lab.profiles.get(&cfg.id);
                    let candidate = Candidate {
                        connection: cfg,
                        route,
                        available: !c.lab.login.contains_key(&cfg.id),
                        authorized: if cfg.chatgpt_registration.is_some() {
                            c.lab.plan_enabled
                                && slot
                                    .and_then(|s| s.account.as_ref())
                                    .is_some_and(ChatAccount::can_infer)
                        } else {
                            slot.is_some_and(|s| s.has_key) || cfg.is_local()
                        },
                        proofs: slot.map_or(&[], |s| s.proofs.as_slice()),
                    };
                    let p = a.preview(&mut c.research, k.target, &candidate, &query, &materials)?;
                    previews.push(p);
                }
                c.research.action_round(previews, budget)
            } else {
                c.research
                    .round(k.target, &query, &materials, &recipients, budget)
            }
        })();
        let plan = match plan {
            Ok(plan) => plan,
            Err(e) => {
                c.research.stop_budget(budget);
                return Err(e);
            }
        };
        let ready = Prepared {
            id: c.ticket(),
            key: k,
            plan: Plan::Round(plan),
            stamps,
            budget: Some(budget),
            action_name: name,
            translation: None,
            destination,
        };
        self.lab_preview(c, ready);
        Ok(())
    }
    pub(super) fn lab_compose_action(
        &mut self,
        c: &mut Core,
        k: Key,
        a: A,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        match a {
            A::NewChat => {
                if c.lab.acquiring(k) || c.lab.draft(k).pending > 0 {
                    return Err("仍在采集，请先完成或取消".into());
                }
                if let Some(p) = self.lab_ui.confirm.take() {
                    p.release(c)
                }
                let recipients = c.lab.draft(k).recipients.clone();
                let questions = std::mem::take(&mut c.lab.draft(k).questions);
                c.lab.drafts.insert(
                    k,
                    Draft {
                        recipients,
                        questions,
                        ..Draft::default()
                    },
                );
                self.set(Field::Question, "", w, cx);
                self.lab_reset(Section::Home);
            }
            A::Clear => {
                if c.lab.acquiring(k) {
                    return Err("本机资料仍在核对".into());
                }
                let d = c.lab.draft(k);
                if d.pending > 0 {
                    return Err("资料处理中".into());
                }
                d.papers.clear();
                d.read_errors.clear();
            }
            A::Compose => self.lab_prepare(c, k, cx)?,
            _ => {}
        }
        Ok(())
    }
    pub(super) fn lab_draft_action(
        &mut self,
        c: &mut Core,
        k: Key,
        a: D,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        match a {
            D::Grab(mode) => c.lab_grab(k, k.target, mode)?,
            D::Toggle(t, rev) => {
                if !self.lab_ui.tab_choices.remove(&(t, rev)) {
                    if c.lab_capture_revision(k, t)? != rev {
                        return Err("线路已变化，请重新选择".into());
                    }
                    self.lab_ui.tab_choices.retain(|(old, _)| old.tab != t.tab);
                    if self.lab_ui.tab_choices.len() >= 30 {
                        return Err("至多选择 30 个页面".into());
                    }
                    self.lab_ui.tab_choices.insert((t, rev));
                }
            }
            D::RetryRead(t, mode, route) => {
                if !c.lab.drafts.get(&k).is_some_and(|d| {
                    d.read_errors
                        .iter()
                        .any(|r| r.grab.source == t && r.grab.mode == mode && r.grab.route == route)
                }) || c.lab_capture_revision(k, t)? != route
                {
                    return Err("原页面或线路已变化，请重新选择".into());
                }
                c.lab_grab(k, t, mode)?;
            }
            D::DismissRead(t, mode) => c
                .lab
                .draft(k)
                .read_errors
                .retain(|e| e.grab.source != t || e.grab.mode != mode),
            D::Batch => {
                let choices = std::mem::take(&mut self.lab_ui.tab_choices);
                if choices.is_empty() {
                    return Err("请先选择页面".into());
                }
                let pages =
                    c.b.in_space(k.target.workspace)
                        .filter(|t| {
                            c.lab_capture_revision(k, t.target())
                                .is_ok_and(|rev| choices.contains(&(t.target(), rev)))
                        })
                        .map(|t| t.target())
                        .collect::<Vec<_>>();
                if pages.is_empty() {
                    return Err("原页面或线路已变化，请重新选择".into());
                }
                let mut failed = choices.len() - pages.len();
                for t in pages {
                    if c.lab_grab(k, t, ReadMode::Page).is_err() {
                        failed += 1;
                    }
                }
                if failed > 0 {
                    c.lab.msg(
                        k,
                        format!("{failed} 页已变化、未就绪或超过本批上限，其余逐页采集"),
                        Tone::Warn,
                    );
                }
                self.lab_reset(Section::Home);
            }
            D::Remember(id, version, keep) => self.lab_remember(c, k, id, version, keep)?,
            D::Recall(id, version) => self.lab_recall(c, k, id, version)?,
            D::Record(id, version) => {
                let r = self
                    .draft
                    .rows
                    .iter()
                    .find(|r| {
                        r.scope == k.scope()
                            && r.id == id
                            && r.version == version
                            && !r.private
                            && !r.excluded
                    })
                    .ok_or("所选记录不属于当前资料集")?;
                c.lab_acquire(k, memory::pin(r), memory::Acquire::Record)?;
            }
            D::Reference(id, version, kind) => {
                if self.lab_ui.source_kind != Some(kind) {
                    return Err("先确认所选的资料类别".into());
                }
                let row = self
                    .draft
                    .rows
                    .iter()
                    .find(|r| {
                        r.scope == k.scope() && r.kind == kind && r.id == id && r.version == version
                    })
                    .ok_or("所选条目已变化")?;
                c.lab_acquire(k, memory::pin(row), memory::Acquire::Reference(kind))?;
            }
            D::File => {
                let path = PathBuf::from(self.text(field(13), cx).trim().trim_matches('"'));
                let id = paper_id(c);
                let tx = c.lab.inbox.tx.clone();
                let d = c.lab.draft(k);
                if d.pending > 0 {
                    return Err("本批仍在处理".into());
                }
                d.pending += 1;
                c.lab.files.insert((k, id));
                c.tasks.spawn_blocking(move || {
                    let _ = tx.send(Mail::File(k, id, pictures::article(&path, id, k.target)));
                });
                self.set(field(13), "", w, cx);
            }
            D::EditImage(id, cover) => {
                let percent = pictures::rect(&self.text(field(12), cx))?;
                let paper = c
                    .lab
                    .draft(k)
                    .papers
                    .iter()
                    .find(|p| p.item.id == id)
                    .ok_or("截图已移除")?;
                let bytes = paper.item.image_bytes().ok_or("请选择截图")?.to_vec();
                let target = paper.item.target;
                if c.lab.images.contains_key(&(k, id)) {
                    return Err("截图正在处理".into());
                }
                c.lab.images.insert((k, id), target.tab);
                c.lab.draft(k).pending += 1;
                let tx = c.lab.inbox.tx.clone();
                c.tasks.spawn_blocking(move || {
                    let _ = tx.send(Mail::Image(
                        k,
                        id,
                        pictures::edit(&bytes, id, target, percent, cover),
                    ));
                });
            }
            D::CopyImage(id, version) | D::SaveSelection(id, version) => {
                let Section::Source(i) = self.lab_ui.section else {
                    return Err("请先打开需要交接的内容".into());
                };
                if self.lab_ui.confirm.is_some() || c.lab.images.contains_key(&(k, id)) {
                    return Err("请等待处理完成并再次核对".into());
                }
                let p = c
                    .lab
                    .drafts
                    .get(&k)
                    .and_then(|d| d.papers.get(i))
                    .filter(|p| {
                        p.item.id == id
                            && p.item.version == version
                            && scope(p.item.target) == k.scope()
                    })
                    .ok_or("资料已变化，请重新预览")?;
                let v = &p.item;
                if matches!(a, D::CopyImage(..)) {
                    let bytes = v.image_bytes().ok_or("截图已失效")?;
                    if v.kind != Kind::Image || p.thumbnail.is_none() {
                        return Err("请先预览所选截图".into());
                    }
                    cx.write_to_clipboard(gpui::ClipboardItem::new_image(
                        &gpui::Image::from_bytes(gpui::ImageFormat::Png, bytes.to_vec()),
                    ));
                    self.say("已复制预览中的截图。没有粘贴到网页");
                } else {
                    if v.kind != Kind::Selection || v.body.trim().is_empty() {
                        return Err("请选择需要保存的回答片段".into());
                    }
                    let note = Record {
                        scope: k.scope(),
                        kind: RecordKind::Note,
                        title: format!("网页选段 · {}", short(&v.title, 80)),
                        url: v.url.clone(),
                        body: v.body.clone(),
                        tab: v.target.tab,
                        document: v.target.document,
                        ..Default::default()
                    };
                    let stamps = p.stamp.iter().cloned().collect();
                    let sites = (!v.url.is_empty())
                        .then(|| v.url.clone())
                        .into_iter()
                        .collect();
                    local::save_record(c, k, note, None, stamps, sites)?;
                }
            }
            D::Remove(id) => {
                if c.lab.images.contains_key(&(k, id)) {
                    return Err("请等待图像处理完成".into());
                }
                c.lab.draft(k).papers.retain(|p| p.item.id != id);
                if matches!(self.lab_ui.section, Section::Source(_)) {
                    self.lab_back(c, w, cx);
                }
            }
            D::Page(p) => {
                self.lab_ui.source_page = p;
                if let Some(layer) = self.lab_scroll() {
                    layer.scroll = 0.;
                }
            }
            D::Template(index) => {
                if index.is_some_and(|i| c.lab.config.actions.get(i).is_none()) {
                    return Err("该动作已移除".into());
                }
                let d = c.lab.draft(k);
                d.action = index;
                if d.recipients_locked.is_empty() && !d.explicit_recipient {
                    d.recipients.clear();
                    self.lab_choose_default(c, k);
                }
                self.lab_reset(Section::Home);
            }
            D::Customize(index) => {
                let a = c
                    .lab
                    .config
                    .actions
                    .get(index)
                    .ok_or("该动作已移除")?
                    .clone();
                self.set(field(0), &a.name, w, cx);
                self.set(field(1), &a.instruction, w, cx);
                self.set(field(20), &a.icon, w, cx);
                self.set(field(21), &a.explanation, w, cx);
                self.set(field(22), a.shortcut.as_deref().unwrap_or(""), w, cx);
                self.lab_ui.action_edit = Some(a);
                self.lab_go(Section::EditTemplate(index));
            }
            D::SaveAction | D::Duplicate => {
                let Section::EditTemplate(i) = self.lab_ui.section else {
                    return Err("编辑器已关闭".into());
                };
                let mut action = self.lab_ui.action_edit.clone().ok_or("没有可用动作")?;
                action.name = self.text(field(0), cx);
                action.instruction = self.text(field(1), cx);
                action.icon = self.text(field(20), cx);
                action.explanation = self.text(field(21), cx);
                action.shortcut = if a == D::Duplicate {
                    None
                } else {
                    shortcut(&self.text(field(22), cx))?
                };
                if action.shortcut.as_ref().is_some_and(|v| {
                    c.b.prefs
                        .shortcuts
                        .lookup(&v.to_ascii_lowercase())
                        .is_some()
                }) {
                    return Err("该快捷键已分配给浏览器，请选择其他字母".into());
                }
                let actions = &mut c.lab.config.actions;
                if let Some(key) = &action.shortcut
                    && actions.iter().enumerate().any(|(n, old)| {
                        n != i
                            && old
                                .shortcut
                                .as_ref()
                                .is_some_and(|other| other.eq_ignore_ascii_case(key))
                    })
                {
                    return Err("快捷键已用于其他动作，请更换一个字母".into());
                }
                if a == D::Duplicate {
                    if actions.len() >= 64 {
                        return Err("最多保存 64 个动作".into());
                    }
                    action.version = 1;
                    action.name.push_str(" 副本");
                    action.shortcut = None;
                    action.validate()?;
                    actions.push(action);
                } else {
                    let old = actions.get_mut(i).ok_or("原动作已移除")?;
                    if old.version != action.version {
                        return Err("动作已在其他窗口更新，请重新打开".into());
                    }
                    *old = old.edit(action)?;
                }
                c.lab_persist()?;
                self.lab_back(c, w, cx);
            }
            D::Format(_)
            | D::Scope(_)
            | D::Destination(_)
            | D::FixedModel(_)
            | D::Network
            | D::ContextMenu => {
                let edit = self
                    .lab_ui
                    .action_edit
                    .as_mut()
                    .ok_or("请先选择需要编辑的动作")?;
                match a {
                    D::Format(v) => edit.output = v,
                    D::Scope(v) => edit.scope = v,
                    D::Destination(v) => edit.destination = v,
                    D::FixedModel(v) => {
                        let model = v
                            .map(|id| {
                                let provider = c.lab_provider(id)?;
                                provider.validate(false)?;
                                Ok::<String, String>(provider.model.clone())
                            })
                            .transpose()?;
                        edit.connection = v;
                        edit.model = model;
                    }
                    D::Network => edit.provider_search ^= true,
                    D::ContextMenu => edit.context_menu ^= true,
                    _ => {}
                }
            }
            D::SaveLocal | D::CopyLocal => {
                if c.lab.acquiring(k) {
                    return Err("本机资料核对完成后可再操作".into());
                }
                let d = c.lab.draft(k);
                if d.pending != 0 {
                    return Err("仍在收集资料，完成后可再操作".into());
                }
                if d.papers.is_empty() {
                    return Err("尚未选择资料".into());
                }
                let body = local_text(d);
                if a == D::CopyLocal {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(body));
                    self.say("已复制所选资料的 Markdown");
                } else {
                    local::save_checked(c, k, "所选研究资料", body)?;
                }
            }
            D::Find | D::Records(_) => {
                if let D::Records(v) = a {
                    if !matches!(
                        v,
                        None | Some(
                            RecordKind::Bookmark
                                | RecordKind::History
                                | RecordKind::Source
                                | RecordKind::Note
                                | RecordKind::Excerpt
                                | RecordKind::Task
                        )
                    ) {
                        return Err("没有此资料类别".into());
                    }
                    self.lab_ui.source_kind = v;
                }
                if c.b.scope_private(k.scope()) {
                    return Err("此身份未开放资料检索".into());
                }
                self.draft.query = self.text(field(16), cx);
                self.draft.rows.clear();
                self.draft.token += 1;
                self.draft.loading = false;
                c.store.query(
                    self.id,
                    self.draft.token,
                    k.scope(),
                    self.lab_ui.source_kind,
                    self.draft.query.clone(),
                )?;
                self.draft.loading = true;
            }
            D::NewBranch => {
                c.lab.draft(k).recipients_locked.clear();
                c.lab.msg(
                    k,
                    "已另开会话草稿。原回答不自动转交，发送前请检查当前资料",
                    Tone::Accent,
                );
            }
        }
        Ok(())
    }
}

fn inputs(c: &Core, k: Key, m: &mut Panel) {
    if c.b.tab(k.target.tab).is_some_and(|t| t.act.restricted) {
        m.explain(
            "此页受保护，已关闭网页内容和截图采集。仍可提问或单独选择本机资料。",
            Tone::Warn,
        );
        return;
    }
    m.keys([
        ("本页", draft(D::Grab(ReadMode::Page)), false),
        ("选段", draft(D::Grab(ReadMode::Selection)), false),
        ("表格", draft(D::Grab(ReadMode::Tables)), false),
        ("截图", draft(D::Grab(ReadMode::Screen)), false),
    ]);
}
fn destination(v: Destination) -> &'static str {
    match v {
        Destination::Conversation => "对话",
        Destination::NoteDraft => "笔记草稿",
        Destination::ReportDraft => "报告草稿",
    }
}
fn display_material(m: &mut Panel, v: &Material, index: usize) {
    m.button(
        &(index + 1).to_string(),
        title(v),
        if v.truncated { "已截短" } else { "查看" },
        cmd(A::Go(Section::Source(index))),
    );
}
impl Shell {
    pub(super) fn lab_compose(
        &self,
        c: &Core,
        k: Key,
        section: Section,
        m: &mut Panel,
        child: bool,
    ) {
        let empty = Draft::default();
        let d = c.lab.drafts.get(&k).unwrap_or(&empty);
        let prepared = self.lab_ui.confirm.as_ref().filter(|p| p.key == k);
        if let Some(p) = prepared
            && p.sources_changed(&c.lab)
            && matches!(section, Section::Review | Section::Source(_))
        {
            m.status("任务曾暂停或资料已变更，请重新预览", Tone::Warn);
            m.key("回到草稿", cmd(A::CancelPreview));
            return;
        }
        let plan = prepared.and_then(|p| p.previews().first());
        match section {
            Section::Home => {
                let action = d.action.and_then(|i| c.lab.config.actions.get(i));
                let active: Vec<_> = d
                    .recipients
                    .iter()
                    .filter_map(|id| c.lab_provider(*id).ok())
                    .map(|v| format!("{} · {}", v.name, v.model))
                    .collect();
                let provider = if active.is_empty() {
                    "选择模型或添加服务".to_string()
                } else {
                    short(&active.join("  +  "), 36)
                };
                let choose = cmd(A::Go(Section::Services));
                let model_hint = match active.len() {
                    0 => "接入",
                    1 => "更改",
                    _ => "比较",
                };
                let elegant = c.b.look(k.target.workspace).style == crate::prefs::Style::Elegant;
                if elegant {
                    // Start with the question, even with no connected model.
                    if !child {
                        m.section("研究问题");
                    }
                    m.input(Field::Question);
                    m.button(
                        "",
                        format!("参考资料   {} / 30", d.papers.len()),
                        "选网页与笔记",
                        cmd(A::Go(Section::Materials)),
                    );
                    inputs(c, k, m);
                    m.line();
                    m.button(
                        "",
                        action.map_or("直接提问", |a| &a.name),
                        "研究动作",
                        cmd(A::Go(Section::Templates)),
                    );
                    m.button("", provider, model_hint, choose);
                } else {
                    m.button("◇", provider, model_hint, choose);
                    m.input(Field::Question);
                    inputs(c, k, m);
                    m.keys([
                        control(
                            &format!("资料  {}", d.papers.len()),
                            A::Go(Section::Materials),
                            !d.papers.is_empty(),
                        ),
                        control(
                            action.map_or("研究动作", |a| &a.name),
                            A::Go(Section::Templates),
                            action.is_some(),
                        ),
                        control("任务", A::Go(Section::Tasks), false),
                    ]);
                }
                if let Some(a) = action {
                    m.label(format!(
                        "{} · {} · {}",
                        mode_label(a.scope),
                        output_label(a.output),
                        destination(a.destination)
                    ));
                }
                if d.pending > 0 {
                    m.status(
                        format!("正在读取 {} 项，本批尚未发送", d.pending),
                        Tone::Accent,
                    )
                }
                if !d.read_errors.is_empty() {
                    m.section("未加入草稿的页面");
                }
                for e in &d.read_errors {
                    let g = e.grab;
                    let name =
                        c.b.resolve(g.source)
                            .map(|t| short(t.display(), 30))
                            .unwrap_or_else(|_| "原页已变化".into());
                    m.explain(format!("{name} · {}", short(&e.message, 130)), Tone::Warn);
                    if c.lab_capture_revision(k, g.source).ok() == Some(g.route) {
                        m.key(
                            "仅重试这一页",
                            draft(D::RetryRead(g.source, g.mode, g.route)),
                        );
                    }
                    m.key("移除此提示", draft(D::DismissRead(g.source, g.mode)));
                }
                if !active.is_empty() {
                    m.action("预览本轮发送内容", cmd(A::Compose));
                } else {
                    m.explain(
                        "本地整理无需模型。也可接入自己的账号或服务，每次发送前核对资料。",
                        Tone::Subtle,
                    );
                    m.keys([
                        control("已有套餐", A::Go(Section::Subscription), false),
                        control("AI 网页", A::Go(Section::Websites), false),
                        ("本机模型", service(ProviderAction::Preset(0)), false),
                    ]);
                }
                if elegant {
                    let n = c
                        .lab
                        .history
                        .iter()
                        .filter(|r| r.key.scope() == k.scope() && !r.finished)
                        .count();
                    m.button(
                        "",
                        "项目任务与存档",
                        if n == 0 {
                            "查看".to_string()
                        } else {
                            format!("{n} 项进行中")
                        },
                        cmd(A::Go(Section::Tasks)),
                    );
                    if !d.papers.is_empty() {
                        m.line();
                        m.section("本轮资料");
                    }
                }
                if d.papers.iter().any(|p| p.item.kind != Kind::Image) {
                    m.button(
                        if elegant { "" } else { "⇄" },
                        "资料包与文本对照",
                        "仅本地",
                        local::action(local::Action::Open),
                    );
                }
                for (i, p) in d.papers.iter().enumerate() {
                    display_material(m, &p.item, i)
                }
                if !d.papers.is_empty() {
                    if d.papers.iter().any(|p| p.item.kind == Kind::Image) {
                        m.label("文字复制和笔记不含图像。打开截图单独核对后可复制实际像素");
                    }
                    m.keys([
                        ("存为笔记", draft(D::SaveLocal), false),
                        ("复制资料", draft(D::CopyLocal), false),
                        control("移除全部", A::Clear, false),
                    ]);
                }
                if !d.recipients_locked.is_empty() {
                    m.key("另开会话再更换模型", draft(D::NewBranch))
                }
                let recent = c
                    .lab
                    .history
                    .iter()
                    .filter(|r| r.key.scope() == k.scope())
                    .take(4)
                    .collect::<Vec<_>>();
                if !recent.is_empty() {
                    m.section("本项目最近任务");
                    for r in recent {
                        m.button(
                            "›",
                            short(&r.title, 30),
                            if r.finished { "查看" } else { "进行中" },
                            cmd(A::Go(Section::Answer(r.study.id(), 0))),
                        );
                    }
                }
                m.line();
                m.label("本轮和后续追问、重试共用请求上限");
                m.input(field(15));
                m.keys([
                    control("新对话", A::NewChat, false),
                    control("服务与套餐", A::Go(Section::Services), false),
                ]);
                if self.portal.active {
                    m.label("Agent 授权需在主窗口选中目标网页后打开。");
                } else {
                    m.tool(Tool::Agent);
                }
                m.tool(Tool::Translate);
            }
            Section::Materials => {
                m.section(format!("已选 {} / 30 项", d.papers.len()));
                inputs(c, k, m);
                if d.papers.iter().any(|p| p.item.kind != Kind::Image) {
                    m.key("本地资料包与文本对照", local::action(local::Action::Open));
                }
                for (i, p) in d.papers.iter().enumerate() {
                    display_material(m, &p.item, i)
                }
                m.key("回到问题", cmd(A::Overview));
                m.section("同一环境的网页");
                for t in
                    c.b.in_space(k.target.workspace)
                        .filter(|t| t.scope() == k.scope() && !t.internal())
                {
                    let Ok(rev) = c.lab_capture_revision(k, t.target()) else {
                        m.label(format!("{} · 未就绪或已交给 Agent", short(t.display(), 28)));
                        continue;
                    };
                    m.toggle(
                        &short(t.display(), 36),
                        self.lab_ui.tab_choices.contains(&(t.target(), rev)),
                        draft(D::Toggle(t.target(), rev)),
                    );
                }
                if !self.lab_ui.tab_choices.is_empty() {
                    m.key("读取勾选页面的正文", draft(D::Batch));
                }
                self.lab_pins(c, k, m);
                m.section("本机资料 · 逐条选择");
                let kind = self.lab_ui.source_kind;
                m.chips(
                    [
                        (None, "近期资料"),
                        (Some(RecordKind::Source), "存档"),
                        (Some(RecordKind::Note), "笔记"),
                        (Some(RecordKind::Excerpt), "摘录"),
                        (Some(RecordKind::Task), "研究报告"),
                        (Some(RecordKind::Bookmark), "书签"),
                        (Some(RecordKind::History), "历史"),
                    ]
                    .into_iter()
                    .map(|(v, label)| (label.into(), draft(D::Records(v)), kind == v))
                    .collect(),
                    3,
                );
                m.input(field(16));
                m.action("检索此项目", draft(D::Find));
                if self.draft.loading {
                    m.label("正在检索本机资料…");
                }
                if let Some(filter @ (RecordKind::Bookmark | RecordKind::History)) = kind {
                    m.explain("不会打开网页。只加入手选条目的标题和公开网站，省略访问时间、具体路径和查询参数。",Tone::Subtle);
                    for r in self
                        .draft
                        .rows
                        .iter()
                        .filter(|r| r.scope == k.scope() && r.kind == filter)
                    {
                        if let Ok(item) = memory::reference(r, k.target) {
                            m.button(
                                "+",
                                short(&item.title, 30),
                                short(&item.url, 26),
                                draft(D::Reference(r.id, r.version, r.kind)),
                            );
                        }
                    }
                }
                for r in self.draft.rows.iter().filter(|r| {
                    r.scope == k.scope()
                        && kind.is_none_or(|selected| r.kind == selected)
                        && !r.private
                        && !r.excluded
                        && matches!(
                            r.kind,
                            RecordKind::Note
                                | RecordKind::Source
                                | RecordKind::Task
                                | RecordKind::Excerpt
                        )
                        && !r.body.trim().is_empty()
                }) {
                    m.button(
                        "+",
                        short(&r.title, 36),
                        format!("版本 {}", r.version),
                        draft(D::Record(r.id, r.version)),
                    );
                    let remembered =
                        c.lab.config.memory.iter().any(|(s, p)| {
                            *s == k.scope() && p.id == r.id && p.version == r.version
                        });
                    m.toggle(
                        "固定此版本",
                        remembered,
                        draft(D::Remember(r.id, r.version, !remembered)),
                    );
                }
                m.section("本地文本文件");
                m.label("仅正文，发送时不含存储路径");
                m.input(field(13));
                m.key("加入草稿", draft(D::File));
            }
            Section::Source(i) => {
                let source = if let Some(p) = plan {
                    p.materials().get(i)
                } else {
                    d.papers.get(i).map(|p| &p.item)
                };
                let Some(v) = source else {
                    m.status("此项已移除", Tone::Warn);
                    return;
                };
                m.section(title(v));
                m.label(format!(
                    "版本 {} · {} 字",
                    v.version,
                    v.body.chars().count()
                ));
                if !v.url.is_empty() {
                    m.paragraph(&v.url)
                }
                if v.truncated {
                    m.status("本轮仅含屏幕所列片段", Tone::Warn)
                }
                if v.kind == Kind::Image {
                    if let Some(p) = d
                        .papers
                        .iter()
                        .find(|p| p.item.id == v.id && p.item.image_bytes() == v.image_bytes())
                    {
                        pictures::preview(m, p);
                        if prepared.is_none() {
                            m.explain("按当前图像的百分比输入左、上、宽、高，例如 10,20,70,40。处理后替换图像。",Tone::Subtle);
                            m.input(field(12));
                            m.keys([
                                ("裁剪", draft(D::EditImage(v.id, false)), false),
                                ("实色遮盖", draft(D::EditImage(v.id, true)), false),
                            ]);
                            m.explain("系统剪贴板可能保留图片。请先遮盖私人内容。", Tone::Subtle);
                            m.key("复制此图到系统剪贴板", draft(D::CopyImage(v.id, v.version)));
                        }
                    } else if let Some(p) = prepared
                        && let Ok(images) = pictures::reviewed(c, p)
                        && let Some(pic) = images.get(&v.id)
                    {
                        pictures::show(m, v, pic)
                    } else {
                        m.status("原图已变化，请取消预览", Tone::Warn)
                    }
                } else {
                    pages(m, &v.body, self.lab_ui.source_page, |p| draft(D::Page(p)));
                }
                if prepared.is_none() {
                    if v.kind == Kind::Selection {
                        m.key(
                            "仅将此选段保存为笔记",
                            draft(D::SaveSelection(v.id, v.version)),
                        );
                    }
                    m.key("从这批资料中移除", draft(D::Remove(v.id)))
                }
            }
            Section::Review => {
                let Some(p) = prepared else {
                    if c.lab
                        .storage
                        .values()
                        .any(|v| matches!(v,Persistence::Check(p) if p.key==k))
                    {
                        m.status("正在确认本轮状态，可返回任务中心", Tone::Subtle);
                    } else {
                        m.status("原核对已结束，请在任务中心查看结果或重新预览", Tone::Warn);
                        m.key("回到草稿", cmd(A::CancelPreview));
                    }
                    m.key("任务中心", cmd(A::Go(Section::Tasks)));
                    return;
                };
                m.section(format!("发送前核对  ·  {}", short(&p.action_name, 26)));
                m.label(format!(
                    "结果去向  {} · 保存前可逐项核对",
                    destination(p.destination)
                ));
                if p.translation.as_ref().is_some_and(|b| !b.applicable(c, k)) {
                    m.status("原文档或所选段落已失效，未发送", Tone::Warn);
                    m.key("返回翻译", cmd(A::CancelPreview));
                    return;
                }
                if let Err(e) = p.sites(c) {
                    m.explain(e, Tone::Warn);
                    m.key("取消预览", cmd(A::CancelPreview));
                    return;
                }
                let images = match pictures::reviewed(c, p) {
                    Ok(images) => images,
                    Err(e) => {
                        m.explain(e, Tone::Warn);
                        m.key("取消预览", cmd(A::CancelPreview));
                        return;
                    }
                };
                match &p.plan {
                    Plan::Round(r) => {
                        m.paragraph(r.summary());
                        m.label(format!(
                            "本组剩余额度  {} 次",
                            c.research.remaining(r.budget())
                        ));
                    }
                    Plan::Test(_, probe) => m.paragraph(probe.preview().summary()),
                }
                if let Some(v) = plan {
                    m.section("发送给模型的规则");
                    m.explain(v.policy_text(), Tone::Subtle);
                    m.section("实际问题");
                    pages(m, v.question(), self.lab_ui.source_page, |n| {
                        draft(D::Page(n))
                    });
                    for (i, item) in v.materials().iter().enumerate() {
                        display_material(m, item, i);
                        if item.kind == Kind::Image
                            && let Some(pic) = images.get(&item.id)
                        {
                            pictures::show(m, item, pic)
                        }
                    }
                }
                m.explain("确认后向上列接收方提交本批内容。取消只能停止继续接收，已提交部分可能产生费用。",Tone::Warn);
                m.keys([
                    control("取消", A::CancelPreview, false),
                    control("确认发送", A::Confirm(p.id), true),
                ]);
            }
            Section::QuickActions => {
                m.section("快捷研究动作");
                for (i, action) in c
                    .lab
                    .config
                    .actions
                    .iter()
                    .enumerate()
                    .filter(|(_, a)| a.context_menu)
                {
                    m.button(
                        &action.icon,
                        &action.name,
                        mode_label(action.scope),
                        cmd(A::Quick(k.target, Some((i, action.version)))),
                    );
                }
                m.key("管理动作", cmd(A::Go(Section::Templates)));
            }
            Section::Templates => {
                m.key("只使用我的问题", draft(D::Template(None)));
                for (i, a) in c.lab.config.actions.iter().enumerate() {
                    m.button(
                        &a.icon,
                        &a.name,
                        mode_label(a.scope),
                        draft(D::Template(Some(i))),
                    );
                    m.button(
                        "⋯",
                        short(&a.explanation, 32),
                        "编辑",
                        draft(D::Customize(i)),
                    );
                }
            }
            Section::EditTemplate(_) => {
                let Some(a) = &self.lab_ui.action_edit else {
                    return;
                };
                m.section(format!("动作  ·  版本 {}", a.version));
                for i in [0, 20, 21, 1] {
                    m.input(field(i));
                }
                m.section("允许的材料");
                m.chips(
                    [
                        DataScope::Question,
                        DataScope::Page,
                        DataScope::Selection,
                        DataScope::Chosen,
                        DataScope::Image,
                    ]
                    .into_iter()
                    .map(|v| (mode_label(v).into(), draft(D::Scope(v)), a.scope == v))
                    .collect(),
                    3,
                );
                m.section("格式与去向");
                m.chips(
                    [
                        Output::Paragraphs,
                        Output::List,
                        Output::Table,
                        Output::Json,
                    ]
                    .into_iter()
                    .map(|v| (output_label(v).into(), draft(D::Format(v)), a.output == v))
                    .collect(),
                    4,
                );
                m.chips(
                    [
                        Destination::Conversation,
                        Destination::NoteDraft,
                        Destination::ReportDraft,
                    ]
                    .into_iter()
                    .map(|v| {
                        (
                            destination(v).into(),
                            draft(D::Destination(v)),
                            a.destination == v,
                        )
                    })
                    .collect(),
                    3,
                );
                m.section("使用模型");
                m.toggle(
                    "按本次选择和默认值",
                    a.connection.is_none(),
                    draft(D::FixedModel(None)),
                );
                for cfg in
                    c.b.providers
                        .iter()
                        .map(|p| &p.config)
                        .filter(|v| !v.model.is_empty())
                {
                    m.toggle(
                        &short(&format!("{} · {}", cfg.name, cfg.model), 34),
                        a.connection == Some(cfg.id)
                            && a.model.as_deref() == Some(cfg.model.as_str()),
                        draft(D::FixedModel(Some(cfg.id))),
                    );
                }
                if let Some(name) = &a.model {
                    m.explain(
                        format!("已固定 {name}。模型变化时会暂停，需重新选择。"),
                        Tone::Subtle,
                    );
                }
                m.toggle("允许服务商联网检索", a.provider_search, draft(D::Network));
                m.toggle("在快捷菜单中显示", a.context_menu, draft(D::ContextMenu));
                m.label("快捷键为 Ctrl + Alt + 单个英文字母，留空取消");
                m.input(field(22));
                m.keys([
                    ("另存副本", draft(D::Duplicate), false),
                    ("保存新版本", draft(D::SaveAction), true),
                ]);
            }
            _ => {}
        }
    }
}

fn shortcut(raw: &str) -> Fallible<Option<String>> {
    let binding = raw.trim().replace(' ', "").to_ascii_uppercase();
    if binding.is_empty() {
        return Ok(None);
    }
    let letter = binding.strip_prefix("CTRL+ALT+").unwrap_or(&binding);
    if letter.len() != 1 || !letter.as_bytes()[0].is_ascii_alphabetic() {
        return Err("请输入一个英文字母或 Ctrl+Alt+字母".into());
    }
    Ok(Some(format!("Ctrl+Alt+{letter}")))
}
impl Core {
    pub fn lab_keys(&self) -> Vec<String> {
        let mut used = HashSet::new();
        let mut conflicts = HashSet::new();
        for action in &self.lab.config.actions {
            let Some(key) = action.shortcut.as_deref() else {
                continue;
            };
            let Ok(Some(binding)) = shortcut(key) else {
                continue;
            };
            let lower = binding.to_ascii_lowercase();
            if !binding.eq_ignore_ascii_case(key) || self.b.prefs.shortcuts.lookup(&lower).is_some()
            {
                continue;
            }
            let Some(letter) = lower.strip_prefix("ctrl+alt+") else {
                continue;
            };
            if !used.insert(letter.to_owned()) {
                conflicts.insert(letter.to_owned());
            }
        }
        let mut result = used
            .into_iter()
            .filter(|k| !conflicts.contains(k))
            .collect::<Vec<_>>();
        result.sort_unstable();
        result
    }
}
impl Shell {
    // Invoked by the host only for Ctrl+Alt without Shift or active editing.
    pub fn lab_shortcut(&self, key: &str) -> Option<Intent> {
        let c = self.shared.try_borrow().ok()?;
        let t = self.context_tab(&c.b)?;
        if c.b.private(t.id) || t.act.restricted || !self.stack.is_empty() || self.using_dock {
            return None;
        }
        let binding = shortcut(key).ok()??;
        if c.b
            .prefs
            .shortcuts
            .lookup(&binding.to_ascii_lowercase())
            .is_some()
        {
            return None;
        }
        let mut matches = c.lab.config.actions.iter().enumerate().filter(|(_, a)| {
            a.shortcut
                .as_deref()
                .is_some_and(|v| v.eq_ignore_ascii_case(&binding))
        });
        let (i, a) = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        Some(cmd(A::Quick(t.target(), Some((i, a.version)))))
    }
    pub fn lab_context(&self, c: &Core, target: Target, m: &mut Panel) {
        if c.b
            .resolve(target)
            .is_ok_and(|t| t.transient.is_none() && !t.act.restricted && !c.b.private(t.id))
        {
            m.key(
                "将此页交给 Agent…",
                cmd(A::Agent(crate::control::Choice::Here(target))),
            );
        }
        if c.b.private(target.tab)
            || self
                .context_tab(&c.b)
                .is_none_or(|t| t.act.restricted || t.target() != target)
        {
            return;
        }
        let actions = c
            .lab
            .config
            .actions
            .iter()
            .enumerate()
            .filter(|(_, a)| a.context_menu)
            .collect::<Vec<_>>();
        if actions.is_empty() {
            return;
        }
        let mut entries = actions
            .iter()
            .take(2)
            .map(|(i, a)| {
                (
                    short(&a.name, 8),
                    cmd(A::Quick(target, Some((*i, a.version)))),
                    false,
                )
            })
            .collect::<Vec<_>>();
        if actions.len() > 2 {
            entries.push(("更多 AI 动作".into(), cmd(A::Quick(target, None)), false));
        }
        m.chips(entries, 3);
    }
    pub(super) fn lab_quick(
        &mut self,
        c: &mut Core,
        target: Target,
        choice: Option<(usize, u64)>,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        if c.b.tab(target.tab).is_some_and(|t| t.act.restricted) {
            return Err("当前页面受保护，研究动作无法读取网页".into());
        }
        if c.b.private(target.tab) || self.context_tab(&c.b).is_none_or(|t| t.target() != target) {
            return Err("请先回到原网页再选择研究动作".into());
        }
        let occupied = self
            .stack
            .iter()
            .chain(self.dock.iter().map(|v| &v.1))
            .any(|l| {
                matches!(
                    l.what.tool(),
                    Some(Tool::Ai | Tool::Translate | Tool::Rules | Tool::Tasks)
                )
            });
        if occupied && (self.lab_ui.confirm.is_some() || self.lab_ui.section == Section::Review) {
            return Err("已保留原预览，请先完成或取消本轮确认".into());
        }
        if occupied
            && matches!(
                self.lab_ui.section,
                Section::EditService
                    | Section::EditTemplate(_)
                    | Section::WebsiteSetup(_)
                    | Section::RuleEdit
                    | Section::WatchNew
                    | Section::ChainEdit
            )
        {
            return Err("请先完成当前编辑，原草稿保持不变".into());
        }
        if occupied
            && self.edits.iter().any(|(f, e)| {
                matches!(f, Field::Question | Field::Secret | Field::Lab(_))
                    && e.read(cx).composing()
            })
        {
            return Err("正在选词，请先完成输入".into());
        }
        let requested = choice
            .map(|(index, version)| {
                let item = c
                    .lab
                    .config
                    .actions
                    .get(index)
                    .filter(|a| a.version == version)
                    .ok_or("动作已更新，请重新打开菜单")?;
                item.validate()?;
                Ok::<_, String>((index, item.scope))
            })
            .transpose()?;
        if !self
            .visible_layer()
            .is_some_and(|l| l.target == target && l.what.tool() == Some(Tool::Ai))
        {
            if self
                .dock
                .as_ref()
                .is_some_and(|(_, l)| l.what.tool() == Some(Tool::Ai) && l.target != target)
            {
                return Err("另一网页的研究面板已停靠，请先收回原面板".into());
            }
            let intent = cmd(A::Quick(target, choice));
            let origin = self
                .hits
                .iter()
                .find(|h| h.action == intent)
                .map_or_else(|| self.anchor(&Intent::Tool(Tool::Ai)), |h| h.r);
            self.show(c, Sheet::Tool(Tool::Ai), intent, origin, 0, w, cx)?;
        }
        let layer = self.visible_layer().cloned().ok_or("研究面板未打开")?;
        let k = Key::new(self.id, &layer);
        if layer.target != target || layer.what.tool() != Some(Tool::Ai) {
            return Err("原网页已变化，未读取资料".into());
        }
        if self.lab_ui.key != Some(k) {
            self.lab_open(c, &layer, w, cx)?;
        }
        if let Some((i, scope)) = requested {
            self.lab_draft_action(c, k, D::Template(Some(i)), w, cx)?;
            let d = c.lab.draft(k);
            if d.pending == 0 && d.papers.is_empty() {
                match scope {
                    DataScope::Page => c.lab_grab(k, k.target, ReadMode::Page)?,
                    DataScope::Selection => c.lab_grab(k, k.target, ReadMode::Selection)?,
                    DataScope::Image => {
                        c.lab
                            .msg(k, "请明确选择截图，预览并遮盖私人内容", Tone::Subtle)
                    }
                    DataScope::Chosen => self.lab_go(Section::Materials),
                    DataScope::Question => self.focus_field(Field::Question, false, w, cx),
                }
            } else {
                c.lab
                    .msg(k, "原草稿仍保留，请核对本次动作需要的资料", Tone::Subtle);
            }
        } else {
            self.lab_go(Section::QuickActions);
        }
        self.ui_dirty = true;
        c.repaint();
        cx.notify();
        Ok(())
    }
}

impl Shell {
    /// Preselect materials only. Reading and sending remain distinct actions.
    pub fn lab_comparison(
        &mut self,
        c: &mut Core,
        target: Target,
        ids: &[Id],
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let key = Key {
            window: self.id,
            target,
        };
        if self.lab_ui.key != Some(key)
            || self.lab_ui.confirm.is_some()
            || self.lab_ui.section != Section::Home
        {
            return Err("研究窗口有待处理内容，先返回问题再创建对比稿".into());
        }
        let mut choices = self.lab_ui.tab_choices.clone();
        let mut ignored = 0usize;
        for &id in ids {
            let Some(t) = c.b.tab(id).filter(|t| t.transient.is_none()) else {
                ignored += 1;
                continue;
            };
            let Ok(rev) = c.lab_capture_revision(key, t.target()) else {
                ignored += 1;
                continue;
            };
            choices.retain(|(old, _)| old.tab != id);
            choices.insert((t.target(), rev));
        }
        if choices.len() > 30 {
            return Err("请选择不超过 30 个页面".into());
        }
        self.lab_append_question(
            c,
            target,
            "请对比所选网页，列出有共识的结论、分歧与各自依据，并逐项标明出处。".into(),
            w,
            cx,
        )?;
        self.lab_ui.tab_choices = choices;
        self.lab_go(Section::Materials);
        let count = self.lab_ui.tab_choices.len();
        c.lab.msg(
            key,
            format!("已勾选 {count} 页，略过 {ignored} 页。请核对来源后再读取，尚未发送。"),
            Tone::Subtle,
        );
        Ok(())
    }
}

#[cfg(test)]
mod shortcut_tests {
    use super::*;
    #[test]
    fn named_chords_have_one_canonical_value() {
        assert_eq!(
            shortcut(" ctrl + alt + z ").unwrap(),
            shortcut("Z").unwrap()
        );
        assert_eq!(shortcut("  ").unwrap(), None);
        for bad in ["Ctrl+N", "Alt+T", "Ctrl+Alt+Shift+P", "数字", "8", "Delete"] {
            assert!(shortcut(bad).is_err());
        }
    }
}
