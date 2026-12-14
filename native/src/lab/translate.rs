//! Translation remains a user-approved research request. Neither a paid
//! request nor a DOM modification is inferred from merely opening this tool.
use super::*;
use zhi_intelligence::Translation;
#[derive(Clone)]
pub(super) struct Batch {
    pub scan: Translation,
    pub key: Key,
    url: String,
    issued: Instant,
}
impl Batch {
    pub(super) fn applicable(&self, c: &Core, k: Key) -> bool {
        self.key == k
            && self.issued.elapsed() < Duration::from_secs(120)
            && c.b.resolve(k.target).is_ok_and(|t| {
                t.url == self.url && !t.act.restricted && !t.act.loading && !t.act.controlled
            })
            && !c.control.active(k.target.tab)
            && c.lab
                .translation
                .captured
                .get(&k)
                .is_some_and(|b| b.scan.batch() == self.scan.batch())
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Site {
    scope: Scope,
    origin: String,
    language: String,
    provider: Id,
    bilingual: bool,
}
enum Stage {
    Scan(bool),
    Applying(Id),
    Restoring,
}
struct Pending {
    key: Key,
    url: String,
    step: Stage,
    started: Instant,
}
#[derive(Default)]
pub(super) struct State {
    pending: HashMap<Id, Pending>,
    captured: HashMap<Key, Batch>,
    choice: HashMap<Key, Id>,
    bilingual: HashMap<Key, bool>,
    completed: HashSet<Target>,
}
impl State {
    pub(super) fn restrict(&mut self, id: Id) {
        self.pending
            .retain(|_, p| p.key.target.tab != id || matches!(p.step, Stage::Restoring));
        self.captured.retain(|k, _| k.target.tab != id);
    }
    pub(super) fn pause(&mut self) {
        self.pending.clear();
        self.captured.clear();
    }
    pub(super) fn workspace_removed(&mut self, id: Id) {
        self.pending.retain(|_, v| v.key.target.workspace != id);
        self.choice.retain(|k, _| k.target.workspace != id);
        self.bilingual.retain(|k, _| k.target.workspace != id);
        self.captured.retain(|k, _| k.target.workspace != id);
        self.completed.retain(|t| t.workspace != id);
    }
    pub(super) fn exclude(&mut self, s: Scope, host: &str) {
        // Restoration is always available, even after an exclusion.
        self.pending.retain(|_, p| {
            p.key.scope() != s || !site_is(&p.url, host) || matches!(p.step, Stage::Restoring)
        });
        self.captured
            .retain(|k, b| k.scope() != s || !site_is(&b.url, host));
    }
    pub(super) fn detach(&mut self, window: Id) {
        self.pending.retain(|_, p| p.key.window != window);
        self.choice.retain(|k, _| k.window != window);
        self.captured.retain(|k, _| k.window != window);
        self.bilingual.retain(|k, _| k.window != window);
    }
    pub(super) fn selected(&self, key: Key) -> Option<Id> {
        self.choice.get(&key).copied()
    }
    pub(super) fn waiting(&self, id: Id) -> bool {
        self.pending.contains_key(&id)
    }
    pub(super) fn holds(&self, tab: Id) -> bool {
        self.pending.values().any(|p| p.key.target.tab == tab)
    }
    pub(super) fn busy(&self) -> usize {
        self.pending.len()
    }
    fn active(&self, k: Key) -> bool {
        self.pending.values().any(|v| v.key == k)
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TranslateAction {
    Scan(bool),
    Provider(Id),
    Language(usize),
    Remember,
    Forget,
    Bilingual,
    Preview,
    Apply(Id, bool),
    Restore,
    Cancel,
    SourcePage(usize),
    Open,
}
use TranslateAction as T;
fn item(v: T) -> Intent {
    cmd(A::Translate(v))
}
const LANGUAGES: [&str; 6] = ["简体中文", "繁體中文", "英语", "日语", "韩语", "法语"];
fn origin(c: &Core, k: Key) -> Fallible<String> {
    let t = c.b.resolve(k.target)?;
    if t.act.restricted {
        return Err("受保护网页不能读取或翻译".into());
    }
    if t.internal() || c.b.scope_private(k.scope()) || t.act.controlled || c.control.active(t.id) {
        return Err("请选择已取回控制的普通网页".into());
    }
    let uri = url::Url::parse(&t.url).map_err(|_| "原链接已变化")?;
    if !uri.has_host() || !matches!(uri.scheme(), "http" | "https") {
        return Err("当前页面没有可核对的网站来源".into());
    }
    Ok(uri.origin().ascii_serialization())
}
fn site(c: &Core, k: Key) -> Option<&Site> {
    let name = origin(c, k).ok()?;
    c.lab
        .config
        .sites
        .iter()
        .find(|p| p.scope == k.scope() && p.origin == name)
}
fn label(c: &Core, k: Key) -> Fallible<&Connection> {
    let id = c
        .lab
        .translation
        .choice
        .get(&k)
        .copied()
        .ok_or("需要选择一项翻译服务")?;
    c.lab_provider(id)
}
fn valid_language(language: &str) -> bool {
    !language.is_empty()
        && language.chars().count() <= 24
        && language
            .chars()
            .all(|c| c.is_alphabetic() || matches!(c, ' ' | '-' | '（' | '）'))
}
impl Core {
    fn lab_translate_page(&mut self, k: Key, step: Stage, a: PageAction) -> Fallible {
        origin(self, k)?;
        let t = self.b.resolve(k.target)?;
        if self.lab.translation.holds(t.id) {
            return Err("翻译页面操作尚未结束".into());
        }
        let url = t.url.clone();
        let id = self.ticket();
        self.page(k.window, k.target, a, Purpose::Lab(id), 0)?;
        if matches!(step, Stage::Scan(_) | Stage::Restoring) {
            self.lab.translation.captured.remove(&k);
        }
        self.lab.translation.pending.insert(
            id,
            Pending {
                key: k,
                url,
                step,
                started: Instant::now(),
            },
        );
        Ok(())
    }
    fn lab_scan_translation(&mut self, k: Key, selection: bool) -> Fallible {
        self.lab_translate_page(
            k,
            Stage::Scan(selection),
            PageAction::TranslateScan { selection },
        )?;
        self.lab.msg(k, "正在本地检查可译文字", Tone::Subtle);
        Ok(())
    }
    pub(super) fn lab_translation_poll(&mut self) {
        let state = &mut self.lab.translation;
        let live = |t: Target| self.b.resolve(t).is_ok() && !self.b.scope_private(scope(t));
        state.choice.retain(|k, _| live(k.target));
        state.bilingual.retain(|k, _| live(k.target));
        state.completed.retain(|&t| live(t));
        state
            .captured
            .retain(|k, b| live(k.target) && b.issued.elapsed() < Duration::from_secs(120));
        let expired = state
            .pending
            .iter()
            .filter(|(_, v)| !live(v.key.target) || v.started.elapsed() > Duration::from_secs(30))
            .map(|(&id, _)| id)
            .collect::<Vec<_>>();
        for id in expired {
            if let Some(p) = self.lab.translation.pending.remove(&id) {
                self.lab
                    .msg(p.key, "原页已变化或检查超时，未自动重新提交", Tone::Warn);
            }
        }
    }
    pub(super) fn lab_translation_reply(
        &mut self,
        id: Id,
        t: Target,
        data: Fallible<serde_json::Value>,
    ) {
        let Some(p) = self.lab.translation.pending.remove(&id) else {
            return;
        };
        let k = p.key;
        let outcome = (|| -> Fallible<String> {
            if t != k.target || self.b.resolve(t)?.url != p.url || self.b.scope_private(k.scope()) {
                return Err("原文档已失效，丢弃迟到回执".into());
            }
            let v = data?;
            let num = |field: &str| v[field].as_u64().ok_or("未收到页面的处理数量");
            match p.step {
                Stage::Scan(selected) => {
                    let scan = Translation::scan(&v, selected)?;
                    let count = scan.segments().len();
                    self.lab.translation.captured.insert(
                        k,
                        Batch {
                            scan,
                            key: k,
                            url: p.url,
                            issued: p.started,
                        },
                    );
                    Ok(format!("已找到 {count} 段文字，尚未发送"))
                }
                Stage::Applying(run) => {
                    if v["ok"] != true {
                        return Err("未收到应用确认，原文可单独恢复".into());
                    }
                    let done = num("applied")?;
                    let skipped = num("skipped")?;
                    self.lab.translation.captured.remove(&k);
                    if done > 0 {
                        self.lab.translation.completed.insert(t);
                    }
                    if let Some(r) = self
                        .lab
                        .history
                        .iter_mut()
                        .find(|r| r.study.id() == run && r.key == k)
                    {
                        r.translation_applied = true;
                    }
                    Ok(format!(
                        "已应用 {done} 段，跳过 {skipped} 段。可继续检查新增文字"
                    ))
                }
                Stage::Restoring => {
                    if v["ok"] != true {
                        return Err("尚未确认原文恢复结果".into());
                    }
                    let done = num("restored")?;
                    let skipped = num("skipped")?;
                    self.lab.translation.completed.remove(&t);
                    Ok(format!("已恢复 {done} 段，保留网页自行改动的 {skipped} 段"))
                }
            }
        })();
        match outcome {
            Ok(text) => self.lab.msg(k, text, Tone::Good),
            Err(e) => self.lab.msg(k, e, Tone::Warn),
        }
        self.repaint();
    }
}
impl Shell {
    pub(super) fn lab_open_translation(
        &mut self,
        c: &mut Core,
        k: Key,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        let selected = site(c, k).cloned();
        let language = selected
            .as_ref()
            .map_or("简体中文", |s| s.language.as_str());
        self.set(Field::Lab(34), language, w, cx);
        if let Some(p) = selected {
            c.lab.translation.choice.entry(k).or_insert(p.provider);
            c.lab.translation.bilingual.entry(k).or_insert(p.bilingual);
        } else if let Some(&id) = c.lab.drafts.get(&k).and_then(|d| d.recipients.first()) {
            c.lab.translation.choice.entry(k).or_insert(id);
        }
        if !c.lab.translation.active(k)
            && !c.lab.translation.captured.contains_key(&k)
            && let Err(e) = c.lab_scan_translation(k, true)
        {
            c.lab.msg(k, e, Tone::Subtle);
        }
    }
    pub(super) fn lab_translate_action(
        &mut self,
        c: &mut Core,
        k: Key,
        a: T,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        match a {
            T::Open => {
                self.lab_go(Section::Translate);
                self.lab_open_translation(c, k, w, cx);
            }
            T::Scan(selected) => {
                c.lab_scan_translation(k, selected)?;
                self.lab_ui.source_page = 0;
                self.lab_go(Section::Translate);
            }
            T::Cancel => {
                c.lab
                    .translation
                    .pending
                    .retain(|_, p| p.key != k || !matches!(p.step, Stage::Scan(_)));
                c.lab.translation.captured.remove(&k);
                c.lab.msg(k, "已停止采集。没有提交新的翻译请求", Tone::Good);
            }
            T::Provider(id) => {
                let provider = c.lab_provider(id)?;
                provider.validate(false)?;
                c.lab_route(k.target, provider)?;
                c.lab.translation.choice.insert(k, id);
            }
            T::Language(index) => {
                self.set(
                    Field::Lab(34),
                    *LANGUAGES.get(index).ok_or("请选择目标语言")?,
                    w,
                    cx,
                );
            }
            T::Bilingual => {
                let value = c.lab.translation.bilingual.entry(k).or_insert(true);
                *value ^= true;
            }
            T::Remember | T::Forget => {
                let name = origin(c, k)?;
                let pref = if a == T::Remember {
                    let language = self.text(Field::Lab(34), cx).trim().to_string();
                    if !valid_language(&language) {
                        return Err("目标语言名称无效".into());
                    }
                    let provider = label(c, k)?.id;
                    let bilingual = c.lab.translation.bilingual.get(&k).copied().unwrap_or(true);
                    Some(Site {
                        scope: k.scope(),
                        origin: name.clone(),
                        language,
                        provider,
                        bilingual,
                    })
                } else {
                    None
                };
                if pref.is_some() && site(c, k).is_none() && c.lab.config.sites.len() >= 256 {
                    return Err("请先清理不再使用的网站偏好".into());
                }
                c.lab
                    .config
                    .sites
                    .retain(|s| s.scope != k.scope() || s.origin != name);
                if let Some(p) = pref {
                    c.lab.config.sites.push(p);
                }
                c.lab_persist()?;
                c.lab
                    .msg(k, "已更新此项目和网站的偏好，不会自动发送", Tone::Good);
            }
            T::SourcePage(i) => self.lab_ui.source_page = i,
            T::Preview => {
                let b = c
                    .lab
                    .translation
                    .captured
                    .get(&k)
                    .cloned()
                    .ok_or("先选择网页文字或重新读取")?;
                if !b.applicable(c, k) {
                    return Err("段落已过期或原页已变化，请重新读取".into());
                }
                if c.lab
                    .history
                    .iter()
                    .any(|r| r.key == k && !r.finished && r.translation.is_some())
                {
                    return Err("本页仍有一批翻译正在运行，请先完成或取消".into());
                }
                let cfg = label(c, k)?.clone();
                let route = c.lab_route(k.target, &cfg)?;
                let language = self.text(Field::Lab(34), cx).trim().to_owned();
                let id = c.ticket();
                let preview = c.research.translation_preview(
                    &cfg,
                    k.target,
                    &route,
                    &b.scan,
                    &language,
                    (1u64 << 62) | id,
                )?;
                let budget = c.research.budget(2)?;
                let round = match c.research.single_round(preview, budget) {
                    Ok(v) => v,
                    Err(e) => {
                        c.research.stop_budget(budget);
                        return Err(e);
                    }
                };
                let scope = if b.scan.selected {
                    "选段"
                } else {
                    "网页正文"
                };
                self.lab_preview(
                    c,
                    Prepared {
                        id,
                        key: k,
                        plan: Plan::Round(round),
                        stamps: vec![],
                        budget: Some(budget),
                        action_name: format!("翻译{scope} · {language}"),
                        translation: Some(b),
                        destination: Destination::Conversation,
                    },
                );
            }
            T::Apply(id, bilingual) => {
                let r = c.lab.run(k, id)?;
                let b = r
                    .translation
                    .as_ref()
                    .filter(|b| b.applicable(c, k))
                    .ok_or("原页面或段落已变化，未写入网页")?;
                let col = r.study.columns().first().ok_or("未找到翻译")?;
                if r.translation_applied || col.state() != AiState::Completed {
                    return Err("本次译文不能重新应用".into());
                }
                let values = b.scan.values(col.text())?;
                let batch = b.scan.batch().to_owned();
                c.lab_translate_page(
                    k,
                    Stage::Applying(id),
                    PageAction::TranslateApply {
                        batch,
                        values,
                        bilingual,
                    },
                )?;
            }
            T::Restore => {
                c.lab_translate_page(k, Stage::Restoring, PageAction::TranslateRestore)?
            }
        }
        Ok(())
    }
    pub(super) fn lab_translate(&self, c: &Core, k: Key, m: &mut Panel, cx: &Cx) {
        m.title = "翻译".into();
        if let Err(e) = origin(c, k) {
            m.explain(e, Tone::Warn);
            return;
        }
        let local = &c.lab.translation;
        m.keys([
            ("划词", item(T::Scan(true)), false),
            ("网页正文", item(T::Scan(false)), false),
            ("恢复原文", item(T::Restore), false),
        ]);
        if local.active(k) {
            if local
                .pending
                .values()
                .any(|p| p.key == k && matches!(p.step, Stage::Scan(_)))
            {
                m.key("取消读取", item(T::Cancel));
            } else {
                m.status("等待原页面返回处理结果", Tone::Subtle)
            }
        }
        let lang = self.text(Field::Lab(34), cx);
        m.input(Field::Lab(34));
        m.chips(
            LANGUAGES
                .iter()
                .enumerate()
                .map(|(i, &l)| (l.into(), item(T::Language(i)), lang == l))
                .collect(),
            3,
        );
        if let Ok(cfg) = label(c, k) {
            m.status(format!("{} · {}", cfg.name, cfg.model), Tone::Accent);
            if let Ok(route) = c.lab_route(k.target, cfg).and_then(|v| v.label()) {
                m.label(format!(
                    "{} · {}",
                    if cfg.is_local() {
                        "本机端点"
                    } else {
                        "需要联网"
                    },
                    route
                ));
            } else {
                m.status("当前线路未就绪", Tone::Warn);
            }
        } else {
            m.status("请指定翻译使用的模型", Tone::Warn);
        }
        let choices =
            c.b.providers
                .iter()
                .map(|p| &p.config)
                .filter(|p| !p.model.is_empty())
                .map(|p| {
                    (
                        short(&format!("{} · {}", p.name, p.model), 21),
                        item(T::Provider(p.id)),
                        local.choice.get(&k) == Some(&p.id),
                    )
                })
                .collect();
        m.chips(choices, 2);
        m.key("服务与账号", cmd(A::Go(Section::Services)));
        if let Some(b) = local.captured.get(&k) {
            m.action("预览本批翻译", item(T::Preview));
            m.label(format!(
                "{} 段 · {}",
                b.scan.segments().len(),
                if b.scan.more {
                    "还有后续段落"
                } else {
                    "本次可见范围"
                }
            ));
            if b.scan.truncated {
                m.explain(
                    "本页文字节点过多，已在安全上限处停止。可改用划词范围。",
                    Tone::Warn,
                );
            }
            let text = b
                .scan
                .segments()
                .iter()
                .map(|s| s.text.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            compose::pages(m, &text, self.lab_ui.source_page, |i| {
                item(T::SourcePage(i))
            });
        }
        m.explain("每批只提交选中的正文。表单、代码和媒体不参与替换。重新读取可检查动态新增内容，未确认的下一批不会发送。",Tone::Subtle);
        m.toggle(
            "优先双语对照",
            local.bilingual.get(&k).copied().unwrap_or(true),
            item(T::Bilingual),
        );
        m.key("记住本站语言与服务", item(T::Remember));
        if site(c, k).is_some() {
            m.key("移除本站偏好", item(T::Forget))
        }
        for r in c
            .lab
            .history
            .iter()
            .filter(|r| r.key == k && r.translation.is_some())
            .take(4)
        {
            m.button(
                "译",
                &r.title,
                if r.finished { "查看" } else { "进行中" },
                cmd(A::Go(Section::Answer(r.study.id(), 0))),
            );
        }
        m.key("任务中心", cmd(A::Go(Section::Tasks)));
    }
    pub(super) fn lab_translate_result(&self, c: &Core, k: Key, r: &Run, b: &Batch, m: &mut Panel) {
        let Some(col) = r.study.columns().first() else {
            return;
        };
        let id = r.study.id();
        if col.state() != AiState::Completed {
            if !col.text().is_empty() {
                m.explain(short(col.text(), 400), Tone::Subtle)
            }
            m.key("返回翻译", item(T::Open));
            return;
        }
        let values = match b.scan.values(col.text()) {
            Ok(v) => v,
            Err(e) => {
                m.explain(e, Tone::Warn);
                m.paragraph(short(col.text(), 2048));
                m.key("重新选择", item(T::Open));
                return;
            }
        };
        let default = c.lab.translation.bilingual.get(&k).copied().unwrap_or(true);
        if !r.translation_applied && b.applicable(c, k) && !c.lab.translation.active(k) {
            m.keys([
                ("应用双语对照", item(T::Apply(id, true)), default),
                ("只看译文", item(T::Apply(id, false)), !default),
            ]);
        } else if !r.translation_applied {
            m.explain(
                "段落已过期、正在处理或原页已变化。此处仍可对照原文。",
                Tone::Subtle,
            )
        }
        if r.key == k {
            m.keys([
                ("恢复原文", item(T::Restore), false),
                ("检查下一批", item(T::Scan(false)), false),
            ]);
        }
        m.key("返回翻译", item(T::Open));
        m.section("原文与译文");
        for (source, (_, translated)) in b.scan.segments().iter().zip(values) {
            m.explain(&source.text, Tone::Subtle);
            m.paragraph(translated);
            m.line();
        }
        m.keys([
            (
                "保存笔记",
                cmd(A::Result(output::OutputAction::Note(id, 0))),
                false,
            ),
            (
                "保存整轮",
                cmd(A::Result(output::OutputAction::Save(id))),
                r.saved.is_some(),
            ),
        ]);
        m.key("原始服务回答", cmd(A::Go(Section::RawTranslation(id))));
    }
}
