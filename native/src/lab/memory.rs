//! Explicit bookmarks into versioned research material. A pin contains no
//! title, URL, document, question, token or grant. Only the owner project
//! may fetch its original record and the user selects each use separately.
use super::*;
use compose::DraftAction as D;
fn allowed(record: &Record, s: Scope) -> bool {
    !record.private
        && !record.excluded
        && record.scope == s
        && record.id != 0
        && record.version != 0
        && !record.body.trim().is_empty()
        && matches!(
            record.kind,
            RecordKind::Note | RecordKind::Excerpt | RecordKind::Source | RecordKind::Task
        )
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Acquire {
    Record,
    Reference(RecordKind),
    Pin,
    Recall,
    Index(Id),
}
impl Lab {
    pub(super) fn acquiring(&self, k: Key) -> bool {
        self.storage
            .values()
            .any(|p| matches!(p,Persistence::Acquire(key,..) if *key==k))
    }
}
pub(super) fn pin(record: &Record) -> Stamp {
    Stamp {
        id: record.id,
        version: record.version,
        hash: source_hash(record),
        history: record.kind == RecordKind::History,
        local_origin: None,
    }
}
pub(super) fn attached(r: &Record) -> Stamp {
    let mut stamp = pin(r);
    stamp.local_origin = url::Url::parse(&r.url)
        .ok()
        .filter(|u| matches!(u.scheme(), "http" | "https") && u.has_host())
        .map(|u| format!("{}/", u.origin().ascii_serialization()));
    stamp
}
pub(super) fn source_hash(row: &Record) -> String {
    if matches!(row.kind, RecordKind::History | RecordKind::Bookmark) {
        use sha2::{Digest, Sha256};
        let mut d = Sha256::new();
        d.update((row.kind as u64).to_be_bytes());
        d.update((row.title.len() as u64).to_be_bytes());
        d.update(row.title.as_bytes());
        d.update(row.url.as_bytes());
        format!("{:x}", d.finalize())
    } else {
        row.digest()
    }
}
/// Explicit title and public website only. A visit is no permission to
/// read the current document, visit time, destination path or referrer.
pub(super) fn reference(r: &Record, k: Target) -> Fallible<Material> {
    if r.private || r.excluded || r.scope != scope(k) || r.id == 0 || r.version == 0 {
        return Err("资料不可用".into());
    }
    let kind = match r.kind {
        RecordKind::History => Kind::History,
        RecordKind::Bookmark => Kind::Bookmark,
        _ => return Err("请选择同一身份的书签或历史".into()),
    };
    let url = url::Url::parse(&r.url).map_err(|_| "网站地址无效")?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("不使用内部页面或含身份凭据的记录".into());
    }
    let host = url.domain().filter(|s| {
        s.contains('.')
            && !["local", "internal", "lan", "private", "corp", "localhost"]
                .contains(&s.trim_end_matches('.').rsplit('.').next().unwrap_or(""))
    });
    let website = host.map_or_else(String::new, |h| format!("{}://{h}/", url.scheme()));
    let title = if r.title.trim().is_empty() || r.title.contains("://") || r.title == r.url {
        host.unwrap_or("已隐藏的网站").to_string()
    } else {
        zhi_intelligence::agent_excerpt(&short(&r.title, 140))?
    };
    let text = if website.is_empty() {
        format!("标题 · {title}")
    } else {
        format!("标题 · {title}\n网站 · {website}")
    };
    let mut item = Material::text(
        r.id,
        Target {
            tab: 0,
            document: r.version,
            ..k
        },
        &title,
        &website,
        &text,
    )
    .kind(kind)
    .version(r.version);
    item.truncated = r.title.chars().count() > 140;
    Ok(item)
}
impl Core {
    pub fn lab_privacy(&self, s: Scope) -> (Option<String>, usize) {
        if self.b.scope_private(s) {
            return (None, 0);
        }
        (
            self.lab.last_remote.get(&s).map(|(_, text)| text.clone()),
            self.lab
                .config
                .memory
                .iter()
                .filter(|(scope, _)| *scope == s)
                .count(),
        )
    }
    pub(super) fn lab_remote(&mut self, event: &AiEvent) {
        let s = scope(event.target);
        if event.delivery == Delivery::NotSent
            || self.b.scope_private(s)
            || self
                .lab
                .last_remote
                .get(&s)
                .is_some_and(|(id, _)| *id > event.id)
        {
            return;
        }
        let task = self.lab.history.iter().find(|r| {
            r.study.target() == event.target
                && r.study.columns().iter().any(|col| {
                    col.request == Some(event.id) && col.connection.id == event.connection
                })
        });
        let description = if let Some(r) = task {
            if r.translation.is_some() {
                "翻译"
            } else {
                match r.study.kind() {
                    RoundKind::Analysis => "研究",
                    RoundKind::Review => "互审",
                    RoundKind::Synthesis => "汇总",
                    RoundKind::Retry => "重新提交",
                    RoundKind::Branch => "追问",
                }
            }
        } else if self
            .lab
            .discovery
            .get(&event.id)
            .is_some_and(|d| d.target == event.target && d.provider == event.connection)
        {
            "查询模型"
        } else if self
            .lab
            .tests
            .get(&event.id)
            .is_some_and(|t| t.target == event.target && t.provider == event.connection)
        {
            "能力测试"
        } else {
            return;
        };
        let cfg = task
            .and_then(|r| {
                r.study
                    .columns()
                    .iter()
                    .find(|col| col.request == Some(event.id))
                    .map(|col| &col.connection)
            })
            .or_else(|| self.lab_provider(event.connection).ok());
        let Some(cfg) = cfg.filter(|c| !c.is_local()) else {
            return;
        };
        let state = if event.delivery == Delivery::Acknowledged {
            "已应答"
        } else {
            "送达待核对"
        };
        let label = format!("{} · {description} · {state}", short(&cfg.name, 32));
        self.lab.last_remote.insert(s, (event.id, label));
    }
    pub(super) fn lab_attach_record(&mut self, k: Key, r: &Record) -> Fallible {
        if !allowed(r, k.scope()) {
            return Err("请选择本项目中有正文的普通笔记、摘录、资料或存档".into());
        }
        let kind = match r.kind {
            RecordKind::Source => Kind::Page,
            RecordKind::Excerpt => Kind::Selection,
            _ => Kind::Note,
        };
        let item = Material::text(
            r.id,
            Target {
                tab: 0,
                document: r.version,
                ..k.target
            },
            &r.title,
            &r.url,
            &r.body,
        )
        .version(r.version)
        .kind(kind);
        self.lab_attach(
            k,
            Paper {
                item,
                thumbnail: None,
                stamp: Some(attached(r)),
            },
        )?;
        self.lab
            .msg(k, "已选一个确定版本，发送前还会复核", Tone::Good);
        Ok(())
    }
    pub(super) fn lab_reference(&mut self, k: Key, r: &Record) -> Fallible {
        let item = reference(r, k.target)?;
        self.lab_attach(
            k,
            Paper {
                item,
                thumbnail: None,
                stamp: Some(attached(r)),
            },
        )?;
        self.lab.msg(
            k,
            "仅加入该条标题与网站，未访问网页。请在预览中复核",
            Tone::Good,
        );
        Ok(())
    }
    pub(super) fn lab_acquire(&mut self, k: Key, expected: Stamp, mode: Acquire) -> Fallible {
        let id = expected.id;
        let s = k.scope();
        if self.b.scope_private(s) {
            return Err("原项目或身份已关闭".into());
        }
        if self
            .lab
            .storage
            .values()
            .any(|pending| matches!(pending,Persistence::Acquire(key,pin,_)if *key==k&&pin.id==id))
        {
            return Err("此条资料正在核对".into());
        }
        let op = self.ticket();
        let stamp = expected.clone();
        let index_guard = if let Acquire::Index(id) = mode {
            Some(self.lab_index_guard(k, id, &stamp)?)
        } else {
            None
        };
        self.store.run(k.window, op, move |db| {
            let revoked = || {
                index_guard
                    .as_ref()
                    .is_some_and(|v| !v.load(std::sync::atomic::Ordering::Acquire))
            };
            if revoked() {
                return Err("查找授权已经撤回".into());
            }
            let row = db.get(s, id).map_err(err)?.ok_or("资料已经移除")?;
            let authorized = match mode {
                Acquire::Reference(kind) => {
                    matches!(kind, RecordKind::History | RecordKind::Bookmark)
                        && row.kind == kind
                        && row.scope == s
                        && !row.private
                        && !row.excluded
                }
                _ => allowed(&row, s),
            };
            if revoked()
                || !authorized
                || pin(&row) != stamp
                || db.site_excluded(s, &row.url).map_err(err)?
            {
                return Err("站点已排除或原资料发生变化，请重新选择".into());
            }
            let payload = serde_json::to_value(row).map_err(err)?;
            if revoked() {
                return Err("查找授权已经撤回".into());
            }
            Ok(Update::Lab(payload))
        })?;
        self.lab
            .storage
            .insert(op, Persistence::Acquire(k, expected, mode));
        if !matches!(mode, Acquire::Index(_)) {
            self.lab
                .msg(k, "正在核对本机资料的版本和权限", Tone::Subtle);
        }
        Ok(())
    }
    pub(super) fn lab_acquire_result(
        &mut self,
        k: Key,
        expected: Stamp,
        mode: Acquire,
        response: &Response,
    ) {
        let result = (|| -> Fallible {
            if self
                .lab
                .source_barrier
                .get(&k.scope())
                .is_some_and(|v| *v >= response.op)
            {
                return Err("资料或站点设置已变化，请重新选择".into());
            }
            if mode == Acquire::Recall
                && !self
                    .lab
                    .config
                    .memory
                    .iter()
                    .any(|(s, stamp)| *s == k.scope() && *stamp == expected)
            {
                return Err("该记忆已移除，未读取资料".into());
            }
            let rec: Record = match &response.result {
                Ok(Update::Lab(value)) => serde_json::from_value(value.clone()).map_err(err)?,
                Err(e) => return Err(e.clone()),
                _ => return Err("记忆回执未通过核对".into()),
            };
            if rec.scope != k.scope() || rec.private || rec.excluded || pin(&rec) != expected {
                return Err("资料已变化，请重新选择".into());
            }
            match mode {
                Acquire::Record | Acquire::Recall => self.lab_attach_record(k, &rec),
                Acquire::Index(id) => self.lab_index_record(k, id, &rec),
                Acquire::Reference(kind) if rec.kind == kind => self.lab_reference(k, &rec),
                Acquire::Reference(_) => Err("资料类别已变动，请重新选择".into()),
                Acquire::Pin => {
                    if self.lab.activity.config_locked || !allowed(&rec, k.scope()) {
                        return Err("此版本不可固定".into());
                    }
                    let list = &mut self.lab.config.memory;
                    if !list.iter().any(|(s, p)| *s == k.scope() && p.id == rec.id)
                        && list.iter().filter(|(s, _)| *s == k.scope()).count() >= 60
                    {
                        return Err("此项目已固定 60 项，请先移除不用的记忆".into());
                    }
                    list.retain(|(s, p)| *s != k.scope() || p.id != rec.id);
                    list.push((k.scope(), expected));
                    self.lab_index_modified(k.scope(), rec.id);
                    self.lab_persist()?;
                    self.lab
                        .msg(k, "仅固定此版本，不会自动读取或发送", Tone::Good);
                    Ok(())
                }
            }
        })();
        if let Err(e) = result {
            if let Acquire::Index(id) = mode {
                self.lab_index_failed(k, id, &e);
            } else {
                self.lab.msg(k, e, Tone::Warn);
            }
        }
    }
}
impl Shell {
    pub(super) fn lab_remember(
        &mut self,
        c: &mut Core,
        k: Key,
        id: Id,
        version: u64,
        keep: bool,
    ) -> Fallible {
        if c.lab.activity.config_locked {
            return Err("当前设置锁定，未改动记忆".into());
        }
        if keep {
            let row = self
                .draft
                .rows
                .iter()
                .find(|r| r.id == id && r.version == version && allowed(r, k.scope()))
                .ok_or("所选资料已变化，请重新查找")?;
            return c.lab_acquire(k, pin(row), Acquire::Pin);
        }
        let list = &mut c.lab.config.memory;
        if !list
            .iter()
            .any(|(s, p)| *s == k.scope() && p.id == id && p.version == version)
        {
            return Err("原版本不再固定，请核对当前记忆".into());
        }
        list.retain(|(s, p)| *s != k.scope() || p.id != id);
        c.lab_index_modified(k.scope(), id);
        c.lab_persist()?;
        c.lab.msg(k, "已取消固定，原资料和已选草稿保留", Tone::Good);
        Ok(())
    }
    pub(super) fn lab_recall(&mut self, c: &mut Core, k: Key, id: Id, version: u64) -> Fallible {
        let s = k.scope();
        let expected = c
            .lab
            .config
            .memory
            .iter()
            .find(|(owner, p)| *owner == s && p.id == id && p.version == version)
            .map(|(_, p)| p.clone())
            .ok_or("这条记忆已经移除")?;
        c.lab_acquire(k, expected, Acquire::Recall)
    }
    pub(super) fn lab_pins(&self, c: &Core, k: Key, m: &mut Panel) {
        let s = k.scope();
        m.section("本项目的研究记忆");
        if c.lab.config.memory.iter().any(|(owner, _)| *owner == s) {
            m.key(
                "查找固定记忆 · 原词与相近内容",
                cmd(A::Index(index::Action::Open)),
            );
        }
        m.explain(
            "只固定主动选择的版本。重新使用时逐条加入草稿，确认前不发送。",
            Tone::Subtle,
        );
        for (_, p) in c.lab.config.memory.iter().filter(|(owner, _)| *owner == s) {
            let title = self
                .draft
                .rows
                .iter()
                .find(|row| allowed(row, s) && row.id == p.id && row.version == p.version)
                .map(|r| short(&r.title, 24))
                .unwrap_or_else(|| format!("资料 {}", p.id));
            m.label(format!("{title} · 版本 {}", p.version));
            m.keys([
                ("加入本批", cmd(A::Draft(D::Recall(p.id, p.version))), false),
                (
                    "移除记忆",
                    cmd(A::Draft(D::Remember(p.id, p.version, false))),
                    false,
                ),
            ]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const TARGET: Target = Target {
        workspace: 4,
        environment: 3,
        tab: 2,
        document: 1,
    };
    #[test]
    fn chosen_visit_does_not_turn_into_a_page_read() {
        let mut row = Record {
            id: 17,
            version: 9,
            scope: scope(TARGET),
            kind: RecordKind::History,
            title: "通用标题".into(),
            url: "https://docs.example.invalid/private/route?token=secret#state".into(),
            created_ms: 310_731_115,
            updated_ms: 610_765_324,
            ..Default::default()
        };
        let original = pin(&row);
        let item = reference(&row, TARGET).unwrap();
        assert_eq!(item.target.tab, 0);
        assert_eq!(item.kind, Kind::History);
        assert_eq!(item.version, 9);
        assert_eq!(item.url, "https://docs.example.invalid/");
        assert!(
            !["secret", "private", "token", "310731115", "610765324"]
                .iter()
                .any(|s| item.body.contains(*s))
        );
        row.url = "http://127.0.0.1:4080/intranet?session=xyz".into();
        row.title = row.url.clone();
        assert!(source_hash(&row) != original.hash);
        row.kind = RecordKind::Bookmark;
        row.body = "private bookmark note".into();
        let local = reference(&row, TARGET).unwrap();
        assert!(local.url.is_empty());
        assert!(!local.body.contains("private") && !local.body.contains("127.0.0.1"));
        let stamp = attached(&row);
        assert_eq!(
            stamp.local_origin.as_deref(),
            Some("http://127.0.0.1:4080/")
        );
        assert!(!serde_json::to_string(&stamp).unwrap().contains("127.0.0.1"));
        row.excluded = true;
        assert!(reference(&row, TARGET).is_err());
        row.excluded = false;
        row.private = true;
        assert!(reference(&row, TARGET).is_err());
        row.private = false;
        assert!(
            reference(
                &row,
                Target {
                    environment: 9,
                    ..TARGET
                }
            )
            .is_err()
        );
        row.url = "zhi://settings".into();
        assert!(reference(&row, TARGET).is_err());
    }
}

impl Core {
    /// A formerly ordinary page can become protected at any point. Its old
    /// snapshots and derivative rounds cannot survive a later unlock.
    pub fn lab_restricted(&mut self, tab: Id) {
        let Some(page) = self.b.tab(tab) else { return };
        let scope = page.scope();
        let barrier = self.ticket();
        self.lab.restricted_at.insert(tab, barrier);
        let mut cancelled = HashSet::new();
        let mut revoked = HashSet::new();
        let mut budgets = HashSet::new();
        for run in &self.lab.history {
            if run.source_tabs.contains(&tab) {
                budgets.insert(run.study.budget());
            }
        }
        self.lab.history.retain(|r| {
            if budgets.contains(&r.study.budget()) {
                cancelled.insert(r.key);
                false
            } else {
                true
            }
        });
        for budget in budgets {
            self.research.stop_budget(budget);
        }
        for (&id, test) in &self.lab.tests {
            if test.target.tab == tab || test.tabs.contains(&tab) {
                self.research.cancel(id);
            }
        }
        for (&key, draft) in &mut self.lab.drafts {
            draft.read_errors.retain(|r| r.grab.source.tab != tab);
            draft.papers.retain(|p| {
                if p.item.target.tab == tab {
                    revoked.insert(p.item.id);
                    cancelled.insert(key);
                    false
                } else {
                    true
                }
            });
        }
        let mut removed = vec![];
        self.lab.captures.retain(|_, v| {
            if v.source.tab == tab {
                removed.push(v.key);
                false
            } else {
                true
            }
        });
        self.lab.queued.retain(|(_, v)| {
            if v.source.tab == tab {
                removed.push(v.key);
                false
            } else {
                true
            }
        });
        self.lab.images.retain(|(k, id), source| {
            if *source == tab || revoked.contains(id) {
                removed.push(*k);
                false
            } else {
                true
            }
        });
        for id in revoked {
            self.research.revoke_source(id);
        }
        for k in removed {
            if let Some(d) = self.lab.drafts.get_mut(&k) {
                d.pending = d.pending.saturating_sub(1);
            }
            cancelled.insert(k);
        }
        self.lab.translation.restrict(tab);
        self.lab_restrict_activity(tab, scope);
        for k in cancelled {
            self.lab.msg(k,"页面进入受保护状态，相关草稿资料已移除，关联请求已停止。已投递部分请核对接收方记录。",Tone::Warn);
        }
        self.repaint();
    }
    /// A committed exclusion invalidates even derived answers created from
    /// a different URL on the original site. Existing saved notes stay local.
    pub fn lab_site_blocked(&mut self, s: Scope, host: &str) {
        let Ok(host) = zhi_data::history_host(host) else {
            return;
        };
        if host.is_empty() {
            return;
        }
        self.agent_sources_changed(s);
        self.lab.indexes.retain(|_, v| v.key.scope() != s);
        let barrier = self.ticket();
        self.lab.source_barrier.insert(s, barrier);
        let affected = |v: &str| site_is(v, &host);
        let changed = |t: Target| self.b.resolve(t).is_ok_and(|tab| affected(&tab.url));
        let mut cancelled = HashSet::new();
        let mut budgets = HashSet::new();
        for r in self
            .lab
            .history
            .iter()
            .filter(|r| r.key.scope() == s && r.origins.iter().any(|v| affected(v)))
        {
            budgets.insert(r.study.budget());
            cancelled.insert(r.key);
        }
        for (&id, test) in &self.lab.tests {
            if scope(test.target) == s && test.origins.iter().any(|v| affected(v)) {
                self.research.cancel(id);
            }
        }
        for budget in budgets {
            self.research.stop_budget(budget);
        }
        let mut ids = Vec::new();
        for (&k, d) in self.lab.drafts.iter_mut().filter(|(k, _)| k.scope() == s) {
            d.papers.retain(|p| {
                let blocked = affected(&p.item.url)
                    || (p.item.target.tab != 0 && changed(p.item.target))
                    || p.stamp
                        .as_ref()
                        .and_then(|v| v.local_origin.as_deref())
                        .is_some_and(affected);
                if blocked {
                    ids.push(p.item.id);
                    cancelled.insert(k);
                }
                !blocked
            });
        }
        for id in ids {
            self.research.revoke_source(id);
        }
        let mut removed = Vec::new();
        self.lab.queued.retain(|(_, v)| {
            if v.key.scope() == s && changed(v.source) {
                removed.push(v.key);
                false
            } else {
                true
            }
        });
        self.lab.captures.retain(|_, v| {
            if v.key.scope() == s && changed(v.source) {
                removed.push(v.key);
                false
            } else {
                true
            }
        });
        self.lab.images.retain(|(k, _), _| {
            if k.scope() == s && changed(k.target) {
                removed.push(*k);
                false
            } else {
                true
            }
        });
        for k in removed {
            if let Some(d) = self.lab.drafts.get_mut(&k) {
                d.pending = d.pending.saturating_sub(1);
            }
            cancelled.insert(k);
        }
        self.lab.translation.exclude(s, &host);
        self.lab_block_watches(s, &host);
        self.lab_invalidate_flow(s);
        for k in cancelled {
            self.lab.msg(
                k,
                "该站点已排除，已停止关联请求。已投递部分可能仍被处理，请核对结果",
                Tone::Warn,
            );
        }
        self.repaint();
    }
}

#[cfg(test)]
mod site_tests {
    use super::*;
    #[test]
    fn exclusion_matches_exact_host_without_query_or_cross_site_expansion() {
        assert!(site_is(
            "https://EXAMPLE.ORG/path?not-shared",
            "example.org"
        ));
        assert!(site_is("http://example.org:8080/", "example.org"));
        assert!(!site_is("https://example.org.fake.test/", "example.org"));
        assert!(!site_is("https://docs.example.org/", "example.org"));
        assert!(!site_is("", "example.org"));
    }
}
