//! Volatile, separately approved local recall for pinned material.
use super::*;

use memory::Acquire;
use std::sync::atomic::{AtomicBool, Ordering};
use zhi_intelligence::recall;
const QUERY: Field = Field::Lab(40);
const EXPIRED: &str = "本次索引已清除，请重新选择获准的资料";
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Open,
    Pick(Id, Id, bool),
    Review,
    Build(Id),
    Pause(Id, bool),
    Search(Id, bool),
    Recall(Id, usize),
    Forget(Id),
}
fn action(v: Action) -> Intent {
    cmd(A::Index(v))
}
#[derive(Default)]
pub(super) struct View {
    selected: Vec<Stamp>,
    confirm: Option<(Id, Vec<Stamp>, Instant)>,
}
struct Worker {
    rx: mpsc::Receiver<Result<recall::Index, String>>,
    stop: Arc<AtomicBool>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}
struct ResultSet {
    query: String,
    related: bool,
    rows: Vec<recall::Hit>,
}
pub(super) struct Session {
    pub(super) key: Key,
    pub(super) pins: Vec<Stamp>,
    token: Id,
    allowed: Arc<AtomicBool>,
    updated: Instant,
    next: Instant,
    loading: Option<Instant>,
    paused: bool,
    // Never serialized. Before approval the window owns stamp IDs only.
    samples: Vec<String>,
    labels: Vec<String>,
    trimmed: usize,
    worker: Option<Worker>,
    index: Option<recall::Index>,
    shown: Option<ResultSet>,
}
impl Drop for Session {
    fn drop(&mut self) {
        self.allowed.store(false, Ordering::Release);
    }
}
impl Session {
    fn start(key: Key, pins: Vec<Stamp>, token: Id) -> Self {
        Self {
            key,
            pins,
            token,
            allowed: Arc::new(AtomicBool::new(true)),
            updated: Instant::now(),
            next: Instant::now() + Duration::from_millis(450),
            loading: None,
            paused: false,
            samples: vec![],
            labels: vec![],
            trimmed: 0,
            worker: None,
            index: None,
            shown: None,
        }
    }
    pub(super) fn busy(&self) -> bool {
        !self.paused && self.index.is_none()
    }
    fn belongs(&self, k: Key) -> bool {
        self.key.window == k.window && self.key.scope() == k.scope()
    }
}
fn permitted(config: &Config, s: Scope, pins: &[Stamp]) -> bool {
    !pins.is_empty()
        && pins.len() <= recall::MAX_RECORDS
        && pins.iter().all(|pin| {
            config
                .memory
                .iter()
                .any(|(owner, current)| *owner == s && current == pin)
        })
}
impl Core {
    pub(super) fn lab_index_guard(
        &self,
        k: Key,
        token: Id,
        pin: &Stamp,
    ) -> Fallible<Arc<AtomicBool>> {
        self.lab
            .indexes
            .get(&k.window)
            .filter(|s| {
                s.key == k
                    && s.token == token
                    && !s.paused
                    && s.loading.is_some()
                    && s.pins.get(s.samples.len()) == Some(pin)
                    && permitted(&self.lab.config, k.scope(), &s.pins)
            })
            .map(|s| s.allowed.clone())
            .ok_or_else(|| EXPIRED.into())
    }
    pub(super) fn lab_index_record(&mut self, k: Key, token: Id, record: &Record) -> Fallible {
        let entry = self
            .lab
            .indexes
            .get_mut(&k.window)
            .filter(|v| v.token == token && v.key == k && v.loading.is_some())
            .ok_or(EXPIRED)?;
        if !permitted(&self.lab.config, k.scope(), &entry.pins)
            || entry.pins.get(entry.samples.len()) != Some(&memory::pin(record))
        {
            return Err("所选记忆已更改，已清除临时索引".into());
        }
        let title = short(&record.title, 72);
        let mut source = title.clone();
        source.push('\n');
        let cut = recall::MAX_CHARS.saturating_sub(source.chars().count());
        let mut body = record.body.chars();
        source.extend(body.by_ref().take(cut));
        entry.trimmed += usize::from(body.next().is_some());
        entry.labels.push(title);
        entry.samples.push(source);
        entry.loading = None;
        entry.next = Instant::now() + Duration::from_millis(40);
        Ok(())
    }
    pub(super) fn lab_index_failed(&mut self, k: Key, token: Id, error: &str) {
        if self
            .lab
            .indexes
            .get(&k.window)
            .is_some_and(|v| v.key == k && v.token == token)
        {
            self.lab.indexes.remove(&k.window);
            self.lab
                .msg(k, format!("索引已清除 · {}", short(error, 110)), Tone::Warn);
            self.repaint();
        }
    }
    pub(super) fn lab_poll_indexes(&mut self) {
        if self.lab.indexes.is_empty() {
            return;
        }
        let mut queued = vec![];
        let mut errors = vec![];
        let mut dirty = false;
        for entry in self.lab.indexes.values_mut() {
            let k = entry.key;
            let s = k.scope();
            if entry.updated.elapsed() >= Duration::from_secs(1800)
                || !self.life.interactive()
                || self.b.scope_private(s)
                || (entry.busy() && !permitted(&self.lab.config, s, &entry.pins))
            {
                errors.push((k, entry.token, EXPIRED.to_string()));
                continue;
            }
            if entry.index.is_some() || entry.paused {
                continue;
            }
            if let Some(since) = entry.loading {
                if since.elapsed() > Duration::from_secs(30) {
                    errors.push((k, entry.token, "核查资料超时".to_owned()))
                }
                continue;
            }
            if let Some(worker) = entry.worker.as_ref() {
                match worker.rx.try_recv() {
                    Err(mpsc::TryRecvError::Empty) => continue,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        errors.push((k, entry.token, "本机计算已停止".into()))
                    }
                    Ok(Err(e)) => errors.push((k, entry.token, e)),
                    Ok(Ok(data)) => {
                        entry.index = Some(data);
                        entry.worker = None;
                        entry.samples.clear();
                        dirty = true;
                    }
                }
                continue;
            }
            if Instant::now() < entry.next {
                continue;
            }
            if let Some(pin) = entry.pins.get(entry.samples.len()) {
                entry.loading = Some(Instant::now());
                queued.push((k, entry.token, pin.clone()));
                continue;
            }
            let (tx, rx) = mpsc::channel();
            let stop = Arc::new(AtomicBool::new(false));
            let state = stop.clone();
            let docs = entry.samples.clone();
            self.tasks.spawn_blocking(move || {
                let result = recall::Index::build(&docs, || state.load(Ordering::Acquire));
                if !state.load(Ordering::Acquire) {
                    let _ = tx.send(result);
                }
            });
            entry.worker = Some(Worker { rx, stop });
            dirty = true;
        }
        for (k, token, pin) in queued {
            if let Err(e) = self.lab_acquire(k, pin, Acquire::Index(token)) {
                errors.push((k, token, e));
            }
        }
        for (k, token, e) in errors {
            self.lab_index_failed(k, token, &e)
        }
        if dirty {
            self.repaint()
        }
    }
}

impl Shell {
    pub(super) fn lab_index_action(
        &mut self,
        c: &mut Core,
        k: Key,
        op: Action,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        if op != Action::Open && self.lab_ui.section != Section::Recall {
            return Err("请先打开研究记忆".into());
        }
        let s = k.scope();
        if c.b
            .current(s.workspace)
            .is_none_or(|tab| tab.environment != s.environment)
        {
            return Err("请在原身份的网页上使用研究记忆".into());
        }
        use Action::*;
        match op {
            Open => {
                self.lab_ui.index = View::default();
                self.set(QUERY, "", w, cx);
                self.lab_go(Section::Recall)
            }
            Pick(id, version, select) => {
                let view = &mut self.lab_ui.index;
                view.confirm = None;
                view.selected.retain(|p| p.id != id);
                if select {
                    let (_, pin) = c
                        .lab
                        .config
                        .memory
                        .iter()
                        .find(|(owner, p)| *owner == s && p.id == id && p.version == version)
                        .ok_or("该版本已经移除")?;
                    view.selected.push(pin.clone())
                }
            }
            Review => {
                let selected = &self.lab_ui.index.selected;
                if !permitted(&c.lab.config, s, selected) {
                    return Err("请重新勾选仍获准的记忆".into());
                }
                self.lab_ui.index.confirm = Some((c.ticket(), selected.clone(), Instant::now()));
            }
            Build(token) => {
                let (_, selection, _) = self
                    .lab_ui
                    .index
                    .confirm
                    .take()
                    .filter(|(id, chosen, time)| {
                        token == *id
                            && *chosen == self.lab_ui.index.selected
                            && time.elapsed() < Duration::from_secs(120)
                            && permitted(&c.lab.config, s, chosen)
                    })
                    .ok_or("授权已变化或超时，请再次核对")?;
                if !c.lab.indexes.contains_key(&k.window) && c.lab.indexes.len() >= 4 {
                    return Err("已有四个窗口持有临时索引，请先清除一个".into());
                }
                c.lab
                    .indexes
                    .insert(k.window, Session::start(k, selection, token));
                self.lab_ui.index = View::default();
                self.set(QUERY, "", w, cx);
            }
            Pause(id, paused) => {
                let v = c
                    .lab
                    .indexes
                    .get_mut(&k.window)
                    .filter(|v| v.belongs(k) && v.token == id && v.index.is_none())
                    .ok_or(EXPIRED)?;
                v.paused = paused;
                v.updated = Instant::now();
                if paused {
                    v.worker = None;
                }
            }
            Forget(id) => {
                if c.lab
                    .indexes
                    .get(&k.window)
                    .is_none_or(|v| !v.belongs(k) || v.token != id)
                {
                    return Err(EXPIRED.into());
                }
                c.lab.indexes.remove(&k.window);
                self.lab_ui.index = View::default();
                self.set(QUERY, "", w, cx);
                c.lab.msg(
                    k,
                    "本窗的索引与临时授权已清除，原资料和固定记忆保留",
                    Tone::Good,
                )
            }
            Search(id, related) => {
                let v = c
                    .lab
                    .indexes
                    .get_mut(&k.window)
                    .filter(|v| {
                        v.belongs(k) && v.token == id && permitted(&c.lab.config, s, &v.pins)
                    })
                    .ok_or(EXPIRED)?;
                let query = self.text(QUERY, cx);
                let rows = v
                    .index
                    .as_ref()
                    .ok_or("仍在核对资料")?
                    .search(&query, related)?;
                v.updated = Instant::now();
                v.shown = Some(ResultSet {
                    query,
                    related,
                    rows,
                })
            }
            Recall(id, at) => {
                let entry = c
                    .lab
                    .indexes
                    .get(&k.window)
                    .filter(|v| {
                        v.belongs(k) && v.token == id && permitted(&c.lab.config, s, &v.pins)
                    })
                    .ok_or(EXPIRED)?;
                let current = self.text(QUERY, cx);
                let hit = entry
                    .shown
                    .as_ref()
                    .filter(|r| r.query == current)
                    .and_then(|r| r.rows.iter().find(|h| h.index == at))
                    .ok_or("检索内容已变化，请重新查找")?;
                let stamp = entry.pins.get(hit.index).ok_or(EXPIRED)?;
                self.lab_recall(c, k, stamp.id, stamp.version)?;
            }
        }
        if matches!(op, Review | Build(_) | Forget(_) | Search(..))
            && let Some(l) = self.lab_scroll()
        {
            l.scroll = 0.
        }
        Ok(())
    }

    pub(super) fn lab_index_panel(&self, c: &Core, k: Key, m: &mut Panel, cx: &Cx) {
        let s = k.scope();
        m.title = "在记忆中查找".into();
        let view = &self.lab_ui.index;
        let label = |p: &Stamp| {
            self.draft
                .rows
                .iter()
                .find(|r| {
                    r.scope == s
                        && !r.private
                        && !r.excluded
                        && r.id == p.id
                        && r.version == p.version
                })
                .map(|r| short(&r.title, 26))
                .unwrap_or_else(|| format!("资料 {}", p.id))
        };
        if let Some((id, selected, _)) = &view.confirm {
            m.section(format!("核对 {} 项记忆", selected.len()));
            m.explain("仅在本机读取下列固定版本。每项取标题与正文开头共 4096 字，生成本窗的临时索引。不会访问网页、请求模型或加入草稿。",Tone::Normal);
            if c.lab.indexes.contains_key(&k.window) {
                m.explain("确认重建会立即清除本窗旧索引。", Tone::Warn);
            }
            for v in selected {
                m.label(format!("{} · 版本 {} · #{}", label(v), v.version, v.id));
                m.paragraph(&v.hash);
            }
            if permitted(&c.lab.config, s, selected) {
                m.key("允许本次建立本地索引", action(Action::Build(*id)));
            } else {
                m.status("固定资料已变化，请重新选择", Tone::Warn);
            }
            m.key("取消核对", action(Action::Open));
            return;
        }
        if let Some(v) = c
            .lab
            .indexes
            .get(&k.window)
            .filter(|v| v.belongs(k) && permitted(&c.lab.config, s, &v.pins))
        {
            let token = v.token;
            if let Some(index) = &v.index {
                m.label(format!(
                    "已索引 {} 项 · {} 项只取开头",
                    v.pins.len(),
                    v.trimmed
                ));
                m.input(QUERY);
                m.keys([
                    ("匹配原词", action(Action::Search(token, false)), false),
                    ("找相近内容", action(Action::Search(token, true)), false),
                ]);
                m.key("清除本窗索引与授权", action(Action::Forget(token)));
                if let Some(result) = &v.shown
                    && result.query == self.text(QUERY, cx)
                {
                    m.section(format!(
                        "{} · {} 项",
                        if result.related {
                            "相近线索"
                        } else {
                            "原词匹配"
                        },
                        result.rows.len()
                    ));
                    if result.related {
                        m.explain("按所选资料的字词和共现关系排序。相关程度不代表结论可靠，请单独核对原文。",Tone::Subtle);
                    }
                    for hit in &result.rows {
                        let reason = match hit.kind {
                            recall::Match::Exact => "含原词",
                            recall::Match::SharedWords => "部分词相近",
                            recall::Match::Related => "共同主题",
                        };
                        let p = &v.pins[hit.index];
                        m.label(format!("{} · 版本 {} · #{}", reason, p.version, p.id));
                        m.button(
                            "+",
                            short(&v.labels[hit.index], 28),
                            "加入本批",
                            action(Action::Recall(token, hit.index)),
                        );
                    }
                }
                if index.dimensions() == 0 {
                    m.explain("资料较少或没有共同主题，当前按字词匹配。", Tone::Subtle);
                }
            } else {
                m.status(
                    if v.paused {
                        "已暂停"
                    } else if v.worker.is_some() {
                        "正在本机计算相近内容"
                    } else {
                        "正在核对资料版本与排除设置"
                    },
                    Tone::Accent,
                );
                m.label(format!("{} / {} 项", v.labels.len(), v.pins.len()));
                m.progress(v.labels.len() as f32 / v.pins.len() as f32, Tone::Accent);
                m.key(
                    if v.paused {
                        "继续构建"
                    } else {
                        "暂停构建"
                    },
                    action(Action::Pause(token, !v.paused)),
                );
                m.key("停止并清除授权", action(Action::Forget(token)));
            }
            m.label("本窗的索引不写入备份，30 分钟未使用、切换工作区或身份时清除。");
        }
        m.section(if c.lab.indexes.contains_key(&k.window) {
            "重新选择并构建"
        } else {
            "勾选本次允许查找的资料"
        });
        m.explain(
            "原词匹配与相近内容查找完全在本机进行，不需要模型。仅从下列固定记忆中选择。",
            Tone::Subtle,
        );
        let mut count = 0;
        for (_, pin) in c.lab.config.memory.iter().filter(|(owner, _)| *owner == s) {
            count += 1;
            let marked = view.selected.contains(pin);
            m.button(
                if marked { "✓" } else { "○" },
                label(pin),
                format!("版本 {} · #{}", pin.version, pin.id),
                action(Action::Pick(pin.id, pin.version, !marked)),
            );
        }
        if count == 0 {
            m.label("还没有固定记忆，请返回资料页逐项选择。");
        } else if !view.selected.is_empty() {
            m.key(
                &format!("核对所选 {} 项与范围", view.selected.len()),
                action(Action::Review),
            );
        }
    }
}

impl Core {
    pub fn lab_index_context(&mut self, window: Id, workspace: Id) {
        if self.lab.indexes.get(&window).is_some_and(|r| {
            r.key.scope().workspace != workspace
                || self.b.scope_private(r.key.scope())
                || self
                    .b
                    .current(workspace)
                    .is_none_or(|tab| tab.environment != r.key.scope().environment)
        }) {
            self.lab.indexes.remove(&window);
            self.repaint();
        }
    }
    pub fn lab_index_modified(&mut self, s: Scope, id: Id) {
        let n = self.lab.indexes.len();
        self.lab
            .indexes
            .retain(|_, v| v.key.scope() != s || !v.pins.iter().any(|p| p.id == id));
        if n != self.lab.indexes.len() {
            self.repaint()
        }
    }
}
