use super::*;
use crate::model::Life;

impl Core {
    pub(super) fn configured_filter(&self, env: Id) -> Filter {
        self.sites
            .book
            .policy(env)
            .and_then(|p| p.filter.clone())
            .unwrap_or_else(|| Filter {
                on: !self.b.prefs.filter.is_empty(),
                blocked: self.b.prefs.filter.clone(),
                exceptions: self.b.prefs.exceptions.clone(),
                resource_exceptions: vec![],
                advanced: vec![],
            })
    }
    pub(super) fn site_privacy(&self, env: Id) -> Fallible {
        let Some(p) = self.sites.book.policy(env) else {
            return Ok(());
        };
        if p.third_party.is_some() || p.english.is_some() {
            self.host.send(Command::Privacy {
                env,
                third_party: p.third_party,
                english: p.english,
            })?;
        }
        Ok(())
    }
    pub fn site_filter(&self, env: Id) -> Fallible {
        let rules = self.configured_filter(env);
        let expressions =
            if rules.on && !self.sites.paused.contains(&env) && !rules.advanced.is_empty() {
                serde_json::to_string(&rules.advanced).map_err(|e| e.to_string())?
            } else {
                String::new()
            };
        let blocked = if rules.on && !self.sites.paused.contains(&env) {
            rules.blocked
        } else {
            Vec::new()
        };
        let stamp = now();
        let scopes = if !self.sites.paused.contains(&env) && normal(self, env).is_ok() {
            self.sites
                .book
                .policy(env)
                .into_iter()
                .flat_map(|p| &p.items)
                .filter(|item| !item.active.network.is_empty() && item.active.blocked.is_empty())
                .filter_map(|item| {
                    let until = item
                        .grants
                        .iter()
                        .filter(|(_, g)| g.network_expiry > stamp)
                        .map(|(site, g)| (site.clone(), g.network_expiry.to_string()))
                        .collect::<std::collections::BTreeMap<_, _>>();
                    (!until.is_empty()).then(|| zhi_engine::SubresourceRule {
                        owner: item.id.to_string(),
                        blocked: item.active.network.clone(),
                        until,
                    })
                })
                .collect::<Vec<_>>()
        } else {
            vec![]
        };
        let exceptions = rules.exceptions;
        let resource_exceptions = rules.resource_exceptions;
        self.host.send(if scopes.is_empty() {
            Command::Filter {
                env,
                blocked,
                exceptions,
                resource_exceptions,
                expressions,
            }
        } else {
            Command::ScopedFilter {
                env,
                blocked,
                exceptions,
                resource_exceptions,
                expressions,
                rules: scopes,
            }
        })?;
        self.site_privacy(env)
    }
    pub(super) fn save_sites(
        &mut self,
        window: Id,
        env: Id,
        after: Saved,
        message: &str,
        update: impl FnOnce(&mut Book) -> Fallible,
    ) -> Fallible {
        normal(self, env)?;
        if self.sites.saving.is_some() {
            return Err("正在保存上一项，内容已保留，请稍后重试".into());
        }
        let dest = self
            .sites
            .destination
            .clone()
            .ok_or("站点配置已锁定，保留原件")?;
        let mut next = self.sites.book.clone();
        next.environments
            .retain(|id, _| self.b.env(*id).is_some_and(|e| !e.private));
        update(&mut next)?;
        next.revision = next.revision.checked_add(1).ok_or("站点配置版本异常")?;
        let job = std::thread::Builder::new()
            .name("site-policy".into())
            .spawn(move || dest.commit(next))
            .map_err(|_| "无法启动站点配置保存任务")?;
        self.sites.saving = Some(Saving {
            job,
            window,
            env,
            after,
            message: message.into(),
        });
        self.repaint();
        Ok(())
    }
    fn finish_sites(&mut self) {
        let Some(p) = self.sites.saving.take() else {
            return;
        };
        let result = p
            .job
            .join()
            .map_err(|_| "保存中断，原设置未替换".to_owned())
            .and_then(|r| r);
        match result {
            Ok((dest, book)) => {
                self.sites.book = book;
                self.sites.destination = Some(dest);
                if normal(self, p.env).is_err() {
                    return;
                }
                let mut note = p.message;
                let applied = match p.after {
                    Saved::Filter if self.routes.contains(&p.env) => self.site_filter(p.env),
                    Saved::Privacy if self.routes.contains(&p.env) => self.site_privacy(p.env),
                    Saved::Dark(t) if !self.shutting_down => {
                        if let Some(origin) = option_origin(self, t) {
                            let enabled = self.sites.book.dark(t.environment, &origin);
                            self.apply_site_dark(p.window, t, enabled, false)
                        } else {
                            Ok(())
                        }
                    }
                    Saved::Script(t, key, script) if !self.shutting_down => {
                        note = "授权已保存，正在核对原页面".into();
                        self.run_bundle(p.window, t, key, script, true, true)
                    }
                    _ => Ok(()),
                };
                if let Err(e) = applied {
                    self.error(p.window, format!("设置已保存。{e}"))
                } else if !note.is_empty() {
                    self.notify(p.window, Notice::Message(note))
                }
            }
            Err(e) => self.error(p.window, e),
        }
        self.repaint()
    }
    pub(super) fn site_page(
        &mut self,
        window: Id,
        t: Target,
        action: PageAction,
        kind: ResultKind,
        manual: bool,
    ) -> Fallible {
        let key = self.ticket();
        self.page(window, t, action, Purpose::Site(key), 0)?;
        if matches!(&kind, ResultKind::Look) {
            self.sites.live_mut(t).look_ticket = Some(key);
        }
        self.sites.pending.insert(
            key,
            Pending {
                window,
                target: t,
                kind,
                manual,
                since: Instant::now(),
            },
        );
        Ok(())
    }
    /// The moon button changes only this document. The optional website
    /// policy is stored separately, per environment and exact origin.
    pub fn site_dark(&mut self, window: Id, t: Target, enabled: bool) -> Fallible {
        self.apply_site_dark(window, t, enabled, true)
    }
    fn apply_site_dark(&mut self, window: Id, t: Target, enabled: bool, manual: bool) -> Fallible {
        web_origin(self, t)?;
        if self
            .sites
            .pending
            .values()
            .any(|p| p.target == t && matches!(p.kind, ResultKind::Dark(_)))
        {
            return Err("正在更新网页暗色，请稍候".into());
        }
        if self.b.resolve(t)?.act.dark != enabled {
            self.site_page(
                window,
                t,
                PageAction::Dark { enabled },
                ResultKind::Dark(enabled),
                manual,
            )?;
        }
        self.sites.live_mut(t).dark_manual = manual;
        Ok(())
    }
    pub(super) fn site_look(
        &mut self,
        window: Id,
        t: Target,
        look: &Look,
        preview: &str,
        manual: bool,
    ) -> Fallible {
        if !preview.is_empty() && !store::selector(preview) {
            return Err("请填写简单的类名、标识或元素路径".into());
        }
        self.site_page(
            window,
            t,
            PageAction::Tune {
                font: look.font.clone(),
                size: look.size,
                width: look.width,
                hidden: look.hidden.clone(),
                preview: preview.into(),
            },
            ResultKind::Look,
            manual,
        )?;
        self.sites.live_mut(t).applied = Some(look.clone());
        Ok(())
    }
    pub fn rule_look(
        &mut self,
        window: Id,
        t: Target,
        size: Option<u16>,
        hide: Option<&str>,
        font: Option<&str>,
    ) -> Fallible {
        normal(self, t.environment)?;
        let origin = web_origin(self, t)?;
        if self.b.resolve(t)?.act.controlled {
            return Err("请先取回页面控制".into());
        }
        let mut look = self
            .sites
            .live
            .get(&t)
            .and_then(|v| v.applied.clone())
            .or_else(|| {
                self.sites
                    .book
                    .site(t.environment, &origin)
                    .map(|p| p.look.clone())
            })
            .unwrap_or_default();
        if let Some(size) = size {
            if !(10..=48).contains(&size) {
                return Err("字号应在 10 至 48 之间".into());
            }
            look.size = size;
        }
        if let Some(font) = font {
            if !store::font_name(font) {
                return Err("字体名称格式有误".into());
            }
            look.font = font.into()
        }
        if let Some(hide) = hide {
            for selector in hide.split([',', '，']).map(str::trim) {
                if look.hidden.iter().any(|v| v == selector) {
                    continue;
                }
                if !store::selector(selector) || look.hidden.len() >= 32 {
                    return Err("选择器格式或条数超出限制".into());
                }
                look.hidden.push(selector.into())
            }
        }
        self.site_look(window, t, &look, "", false)
    }
    pub(super) fn run_bundle(
        &mut self,
        window: Id,
        t: Target,
        item: Id,
        script: bool,
        persisted: bool,
        manual: bool,
    ) -> Fallible {
        normal(self, t.environment)?;
        let tab = self.b.resolve(t)?;
        let origin = web_origin(self, t)?;
        if tab.act.restricted {
            return Err("通话、受保护媒体或已填写凭据的网页不运行额外脚本与样式".into());
        }
        if tab.transient.is_some() && (script || manual || !persisted) {
            return Err("查阅页仅沿用已授权的样式，请先转为标签".into());
        }
        if tab.act.life != Life::Live
            || tab.act.doc == 0
            || tab.act.loading
            || tab.act.controlled
            || !self.b.env(t.environment).is_some_and(|e| e.ready())
        {
            return Err("请等待原页面和线路就绪，并先取回控制".into());
        }
        if self.sites.saving.is_some() {
            return Err("站点授权正在更新，请稍后重试".into());
        }
        if self.sites.pending.len() >= 32 {
            return Err("页面任务较多，请稍后重试".into());
        }
        let p = self
            .sites
            .book
            .item(t.environment, item)
            .ok_or("脚本已移除")?;
        let bundle = &p.active;
        if (persisted && !p.may_run(&tab.url, script, now()))
            || !bundle.matches_url(&tab.url)
            || !bundle.blocked.is_empty()
            || (if script {
                bundle.js.is_empty()
            } else {
                bundle.css.is_empty()
            })
        {
            return Err("脚本版本、站点范围或授权已变更".into());
        }
        let marker = (t, item, script, bundle.digest.clone());
        if self.sites.sent.contains(&marker) {
            return Err("本页已经执行过这项内容。请刷新页面后再试".into());
        }
        let base = p.storage_key(&origin);
        let values = p
            .store
            .get(&origin)
            .cloned()
            .unwrap_or_else(|| serde_json::json!({}));
        let hash = bundle.digest.clone();
        let binding = offers::Binding::new(
            &tab.url,
            p,
            self.sites.live.entry(t).or_default(),
            persisted,
        );
        let request = self.op.checked_add(1).ok_or("任务编号异常")?;
        let command = Command::Package {
            tab: t.tab,
            doc: t.document,
            request,
            origin: origin.clone(),
            url: tab.url.clone(),
            script: if script {
                bundle.js.clone()
            } else {
                String::new()
            },
            style: if script {
                String::new()
            } else {
                bundle.css.clone()
            },
            manifest: script.then(|| bundle.manifest.clone()).flatten(),
            grants: if script {
                bundle.grants.clone()
            } else {
                vec![]
            },
            messages: if script {
                bundle.messages.clone()
            } else {
                Default::default()
            },
            values: if script { values } else { Value::Null },
        };
        self.op = request;
        self.host.send(command)?;
        self.sites.sent.insert(marker);
        self.track(
            request,
            ActionRef {
                window,
                target: t,
                task: Purpose::Site(request),
                started: Instant::now(),
            },
        );
        self.sites.pending.insert(
            request,
            Pending {
                window,
                target: t,
                manual,
                kind: ResultKind::Script {
                    item,
                    binding,
                    hash,
                    base,
                    origin,
                    script,
                },
                since: Instant::now(),
            },
        );
        Ok(())
    }
    fn site_store_next(&mut self) {
        let Some(update) = self.sites.stores.pop_front() else {
            return;
        };
        let Some(item) = self.sites.book.item(update.env, update.item) else {
            return;
        };
        if item.active.digest != update.hash {
            if let Some(window) = update.manual {
                self.error(window, "扩展版本已改变，未保存旧设置")
            }
            return;
        }
        if item.store.get(&update.origin) == Some(&update.value) {
            if let Some(window) = update.manual {
                self.notify(window, Notice::Message("扩展设置未改变".into()))
            }
            return;
        }
        let win = update.manual.unwrap_or_else(|| {
            self.b
                .tabs
                .iter()
                .find(|t| t.environment == update.env)
                .map(|t| self.window_for(t.id))
                .unwrap_or(1)
        });
        let status = if update.manual.is_some() {
            "已保存此站点的扩展设置"
        } else {
            ""
        };
        let _ = self
            .save_sites(win, update.env, Saved::Storage, status, move |b| {
                let item = b.item_mut(update.env, update.item)?;
                if item.storage_key(&update.origin) != update.base {
                    return Err("脚本授权或存储已有更新，保留较新内容".into());
                }
                item.store.insert(update.origin, update.value);
                Ok(())
            })
            .map_err(|e| self.error(win, e));
    }
    pub fn site_stop(&mut self) {
        self.finish_sites();
        // At most 32 accepted local storage snapshots. Do not silently drop
        // one because the main window closed between the result and this tick.
        while !self.sites.stores.is_empty() {
            self.site_store_next();
            self.finish_sites()
        }
        self.sites.pending.clear();
        self.sites.later.clear();
        self.sites.live.clear();
    }
    fn enabled_for_document(&mut self, t: Target, url: &str, include_look: bool) {
        // A same-document address change replaces undelivered work. Never
        // dispatch a previous URL's delayed script against a newer path.
        self.sites
            .later
            .retain(|job| job.target != t || !matches!(job.task, Deferred::Script { .. }));
        let Ok(tab) = self.b.resolve(t) else { return };
        if tab.act.restricted || !tab.act.error.is_empty() {
            return;
        }
        let lookup = tab.transient.is_some();
        let Some(origin) = rules::origin(url) else {
            return;
        };
        if normal(self, t.environment).is_err() {
            return;
        }
        if include_look
            && self.sites.book.dark(t.environment, &origin)
            && !self.sites.live.get(&t).is_some_and(|v| v.dark_manual)
        {
            // site_event runs before Core commits the loaded event.
            self.sites.schedule(t, &origin, Deferred::Dark, 0);
        }
        let Some(policy) = self.sites.book.policy(t.environment) else {
            return;
        };
        let look = include_look
            .then(|| policy.origins.get(&origin).map(|s| s.look.clone()))
            .flatten();
        let commands = policy
            .items
            .iter()
            .flat_map(|item| {
                [false, true].into_iter().filter_map(move |script| {
                    if (lookup && script)
                        || !item.may_run(url, script, now())
                        || if script {
                            item.active.js.is_empty()
                        } else {
                            item.active.css.is_empty()
                        }
                    {
                        return None;
                    }
                    let ms = if item.active.timing == "document-idle" {
                        180
                    } else {
                        0
                    };
                    Some((
                        item.id,
                        script,
                        ms,
                        item.active.digest.clone(),
                        item.generation,
                    ))
                })
            })
            .collect::<Vec<_>>();
        if let Some(look) = look.filter(|l| l != &Look::default()) {
            self.sites
                .schedule(t, &origin, Deferred::Appearance(look), 0)
        }
        let address = rules::origin_key(url);
        for (item, script, ms, version, generation) in commands {
            if !self
                .sites
                .sent
                .contains(&(t, item, script, version.clone()))
            {
                self.sites.schedule(
                    t,
                    &origin,
                    Deferred::Script {
                        item,
                        script,
                        generation,
                        version,
                        address,
                    },
                    ms,
                )
            }
        }
    }
    fn poll_sites_continuity(&mut self) {
        let targets = self.sites.live.keys().copied().collect::<Vec<_>>();
        for t in targets {
            if self.b.resolve(t).is_err() {
                self.sites.live.remove(&t);
                continue;
            }
            let visible = self.site_visible(t.tab);
            let Some(o) = option_origin(self, t) else {
                continue;
            };
            let follow = self
                .sites
                .book
                .site(t.environment, &o)
                .is_some_and(|s| s.auto_pip);
            let state = self.sites.live_mut(t);
            state.offers.retain(offers::Offer::fresh);
            let previous = state.visible.replace(visible);
            if follow
                && previous.is_some_and(|v| v != visible)
                && ((!visible && state.player.playing && !state.pip) || (visible && state.pip))
            {
                self.sites.schedule(t, &o, Deferred::Pip(visible), 40);
            }
        }
        self.sites
            .pending
            .retain(|_, p| p.since.elapsed() < Duration::from_secs(30));
        let stale = self
            .sites
            .clearing
            .iter()
            .filter(|(_, (_, _, since))| since.elapsed() > Duration::from_secs(12))
            .map(|(id, (w, _, _))| (*id, *w))
            .collect::<Vec<_>>();
        for (env, win) in stale {
            self.sites.clearing.remove(&env);
            self.error(win, "站点清理未及时返回，请核对原环境后再试");
        }
    }
    pub fn site_poll(&mut self) {
        self.site_file_poll();
        self.site_addon_poll();
        if self
            .sites
            .saving
            .as_ref()
            .is_some_and(|s| s.job.is_finished())
        {
            self.finish_sites()
        }
        if self
            .sites
            .last_tick
            .is_none_or(|last| last.elapsed() >= Duration::from_millis(250))
        {
            self.sites.last_tick = Some(Instant::now());
            self.site_inventory_poll();
            self.poll_sites_continuity();
        }
        if self.sites.saving.is_some() {
            return;
        }
        if !self.sites.stores.is_empty() {
            self.site_store_next();
            return;
        }
        let Some(index) = self
            .sites
            .later
            .iter()
            .position(|job| job.at <= Instant::now())
        else {
            return;
        };
        let Some(job) = self.sites.later.remove(index) else {
            return;
        };
        let t = job.target;
        if option_origin(self, t).as_deref() != Some(&job.origin)
            || (self.b.resolve(t).is_ok_and(|tab| tab.act.restricted)
                && !matches!(job.task, Deferred::Pip(true)))
            || normal(self, t.environment).is_err()
        {
            return;
        }
        let window = self.window_for(t.tab);
        let owner = match &job.task {
            Deferred::Appearance(_) | Deferred::Dark => Some(Tool::Scripts),
            Deferred::Script { item, .. } => self.bundle_owner(t, *item),
            Deferred::Playback(_) | Deferred::Pip(_) => Some(Tool::Media),
        };
        let result = match job.task {
            Deferred::Dark => {
                if !self.sites.book.dark(t.environment, &job.origin)
                    || self.sites.live.get(&t).is_some_and(|v| v.dark_manual)
                    || !self
                        .b
                        .resolve(t)
                        .is_ok_and(|tab| (200..400).contains(&tab.act.status))
                {
                    return;
                }
                self.apply_site_dark(window, t, true, false)
            }
            Deferred::Appearance(look) => {
                if !self
                    .sites
                    .book
                    .site(t.environment, &job.origin)
                    .is_some_and(|s| s.look == look)
                {
                    return;
                }
                self.site_look(window, t, &look, "", false)
            }
            Deferred::Script {
                item,
                script,
                generation,
                version,
                address,
            } => {
                if self
                    .sites
                    .book
                    .item(t.environment, item)
                    .is_none_or(|install| {
                        install.generation != generation || install.active.digest != version
                    })
                    || self.sites.sent.contains(&(t, item, script, version))
                    || !self.b.resolve(t).is_ok_and(|tab| {
                        !tab.act.loading
                            && tab.act.error.is_empty()
                            && (200..400).contains(&tab.act.status)
                            && rules::origin_key(&tab.url) == address
                    })
                {
                    return;
                }
                self.run_bundle(window, t, item, script, true, false)
            }
            Deferred::Playback(p) => {
                if !self
                    .sites
                    .book
                    .site(t.environment, &job.origin)
                    .is_some_and(|s| s.media == Some(p))
                {
                    return;
                }
                self.site_page(
                    window,
                    t,
                    PageAction::MediaPrefs {
                        volume: p.volume as f64 / 100.,
                        rate: p.rate as f64 / 100.,
                        subtitle: p.subtitle.map_or(-1, |v| v as i16),
                    },
                    ResultKind::Playback,
                    false,
                )
            }
            Deferred::Pip(returning) => {
                if self.site_visible(t.tab) != returning
                    || !self
                        .sites
                        .book
                        .site(t.environment, &job.origin)
                        .is_some_and(|s| s.auto_pip)
                {
                    return;
                }
                self.site_page(
                    window,
                    t,
                    PageAction::Playback {
                        command: if returning {
                            Player::Return
                        } else {
                            Player::Follow
                        },
                    },
                    ResultKind::Pip,
                    false,
                )
            }
        };
        if let (Err(msg), Some(owner)) = (result, owner) {
            self.sites.live_mut(t).results.insert(owner, (msg, false));
            self.repaint()
        }
    }
    fn bundle_owner(&self, t: Target, item: Id) -> Option<Tool> {
        let install = self.sites.book.item(t.environment, item)?;
        Some(if install.active.kind == Kind::Manifest {
            Tool::Extensions
        } else {
            Tool::Scripts
        })
    }
    pub fn site_event(&mut self, e: &Event) -> bool {
        let v = &e.data;
        if e.tab == 0 {
            if self.site_addon_event(e) {
                return true;
            }
            if matches!(e.kind.as_str(), "error" | "preview")
                && let Some((window, _)) = self.sites.previews.remove(&e.request)
            {
                if e.kind == "error" {
                    self.error(window, string(&v["message"]))
                }
                return true;
            }
            match e.kind.as_str() {
                "cleared" => {
                    if self
                        .sites
                        .clearing
                        .get(&e.env)
                        .is_some_and(|p| p.1 == e.request)
                        && let Some((window, _, _)) = self.sites.clearing.remove(&e.env)
                    {
                        let mut parts = vec![];
                        if flag(&v["cookies"]) {
                            parts.push(format!("{} 条 Cookie", number(&v["count"])))
                        }
                        if flag(&v["cache"]) {
                            parts.push("HTTP 缓存".into())
                        }
                        let msg = format!("已清理{}。保留站点本地存储", parts.join("和"));
                        self.sites.feedback.insert(e.env, msg.clone());
                        self.notify(window, Notice::Message(msg));
                        self.repaint();
                    }
                }
                "privacy" => {
                    self.sites
                        .privacy_state
                        .insert(e.env, (flag(&v["ok"]), string(&v["message"])));
                    self.repaint();
                }
                "released" => {
                    self.sites.paused.remove(&e.env);
                    self.sites.privacy_state.remove(&e.env);
                }
                "error"
                    if self
                        .sites
                        .clearing
                        .get(&e.env)
                        .is_some_and(|p| p.1 == e.request) =>
                {
                    if let Some((window, _, _)) = self.sites.clearing.remove(&e.env) {
                        self.error(window, string(&v["message"]));
                    }
                    return true;
                }
                _ => {}
            }
            return false;
        }
        if matches!(e.kind.as_str(), "closed" | "crashed" | "document") {
            if self.b.tab(e.tab).is_none_or(|t| {
                (e.env == 0 || t.environment == e.env) && (e.doc == 0 || e.doc >= t.act.doc)
            }) {
                self.sites.clear_document(e.tab);
            }
            return false;
        }
        let Some(tab) = self.b.tab(e.tab) else {
            return false;
        };
        if tab.environment != e.env || !e.doc.eq(&tab.act.doc) || e.doc == 0 {
            return false;
        }
        let t = tab.target();
        if (matches!(e.kind.as_str(), "navigating" | "address")
            || e.kind == "protection" && v["restricted"].as_bool() != Some(false))
            && let Some(state) = self.sites.live.get_mut(&t)
        {
            state.invalidate_offers();
        }
        let Some(origin) = rules::origin(&tab.url) else {
            return false;
        };
        match e.kind.as_str() {
            "navigating" => {
                self.sites.pending_addresses.remove(&t);
            }
            "loaded" if (200..400).contains(&number(&v["status"])) => {
                self.sites.pending_addresses.remove(&t);
                self.enabled_for_document(t, &string(&v["url"]), true)
            }
            "address" if (200..400).contains(&tab.act.status) && tab.act.error.is_empty() => {
                self.sites.pending_addresses.remove(&t);
                let url = string(&v["url"]);
                if rules::origin(&url).as_ref() == Some(&origin) {
                    if tab.act.loading {
                        // Chromium emits loading(true), address, loading(false)
                        // on pushState with no second main-frame load event.
                        self.sites
                            .pending_addresses
                            .insert(t, rules::origin_key(&url));
                    } else {
                        self.enabled_for_document(t, &url, false);
                    }
                }
            }
            "loading" if !flag(&v["loading"]) => {
                if self
                    .sites
                    .pending_addresses
                    .remove(&t)
                    .is_some_and(|expected| {
                        tab.act.error.is_empty()
                            && (200..400).contains(&tab.act.status)
                            && rules::origin_key(&tab.url) == expected
                    })
                {
                    let url = tab.url.clone();
                    self.enabled_for_document(t, &url, false);
                }
            }
            "blocked" => {
                let owner = number(&v["addon"]);
                let label = self
                    .sites
                    .book
                    .item(e.env, owner)
                    .map(|p| p.active.title.clone());
                let state = self.sites.live_mut(t);
                state.blocked = state.blocked.saturating_add(1);
                let mut domain = string(&v["host"]);
                if let Some(name) = label {
                    domain.push_str(&format!(" · {name}"))
                }
                if !state.hosts.contains(&domain) {
                    state.hosts.push_front(domain);
                    state.hosts.truncate(5)
                }
                self.repaint();
            }
            "permission" => {
                if tab.transient.is_some() {
                    let first = self.sites.live_mut(t).permission.is_empty();
                    let result = self.host.send(Command::Permission {
                        tab: t.tab,
                        doc: t.document,
                        request: e.request,
                        allow: false,
                    });
                    let message = format!(
                        "临时查阅未授权「{}」，可转为标签后重试",
                        permission_label(v)
                    );
                    self.sites.live_mut(t).permission = message.clone();
                    if let Err(err) = result {
                        self.error(self.window_for(t.tab), err)
                    } else if first {
                        self.notify(self.window_for(t.tab), Notice::Message(message))
                    }
                    self.repaint();
                    return true;
                }
                let Some(site) = rules::origin(&string(&v["origin"])) else {
                    return false;
                };
                let label = permission_label(v);
                let deny = self
                    .sites
                    .book
                    .site(t.environment, &site)
                    .is_some_and(|s| s.deny);
                self.sites
                    .permissions
                    .insert((e.tab, e.request), (t, label.clone()));
                self.sites.live_mut(t).permission = format!("{site} · {label} 请求中");
                if deny {
                    let result = self.host.send(Command::Permission {
                        tab: t.tab,
                        doc: t.document,
                        request: e.request,
                        allow: false,
                    });
                    if let Err(err) = result {
                        self.error(self.window_for(t.tab), err)
                    }
                    self.repaint();
                    return true;
                }
            }
            "permission_done" => {
                for (target, live) in &mut self.sites.live {
                    if target.environment == t.environment {
                        live.settings = None
                    }
                }
                if let Some((target, label)) = self.sites.permissions.remove(&(e.tab, e.request))
                    && t == target
                {
                    self.sites.live_mut(t).permission = format!(
                        "{label} · {}",
                        if flag(&v["allowed"]) {
                            "已允许，内核可能记住该设置"
                        } else {
                            "已拒绝"
                        }
                    );
                    self.repaint();
                }
            }
            "activity" => {
                let state = self.sites.live_mut(t);
                state.update_media(v);
                if state.media_seen
                    && state.player.ready
                    && !state.player.protected
                    && !tab.act.restricted
                    && !state.auto_applied
                {
                    state.auto_applied = true;
                    if let Some(p) = self
                        .sites
                        .book
                        .site(t.environment, &origin)
                        .and_then(|s| s.media)
                    {
                        self.sites.schedule(t, &origin, Deferred::Playback(p), 25);
                    }
                }
                self.repaint();
            }
            _ => {}
        }
        false
    }
    pub fn site_result(&mut self, key: Id, target: Target, result: Fallible<Value>) {
        let Some(pending) = self.sites.pending.remove(&key) else {
            return;
        };
        if target != pending.target || self.b.resolve(target).is_err() {
            return;
        }
        let win = pending.window;
        let manual = pending.manual;
        if matches!(&pending.kind, ResultKind::Look)
            && self.sites.live.get(&target).and_then(|s| s.look_ticket) != Some(key)
        {
            return;
        }
        if matches!(&pending.kind, ResultKind::Inspect) {
            if let Ok(value) = result {
                self.sites.live_mut(target).update_media(&value);
                self.repaint()
            }
            return;
        }
        if matches!(&pending.kind, ResultKind::Pip)
            && !manual
            && result.is_err()
            && option_origin(self, target)
                .and_then(|o| self.sites.book.site(target.environment, &o))
                .is_some_and(|s| s.quiet_until > now())
        {
            return;
        }
        let owner = match &pending.kind {
            ResultKind::Permissions { .. } | ResultKind::ClearCurrent => Some(Tool::Privacy),
            ResultKind::Fill => Some(Tool::Passwords),
            ResultKind::Look | ResultKind::Pick | ResultKind::Dark(_) => Some(Tool::Scripts),
            ResultKind::Script { item, .. } => self.bundle_owner(target, *item),
            ResultKind::Playback | ResultKind::Pip | ResultKind::MediaMark(_) => Some(Tool::Media),
            ResultKind::Inspect | ResultKind::Pdf => None,
        };
        let outcome = result.and_then(|value| -> Fallible<String> {
            if self.b.resolve(target)?.act.restricted
                && matches!(
                    pending.kind,
                    ResultKind::Script { .. }
                        | ResultKind::MediaMark(_)
                        | ResultKind::Pick
                        | ResultKind::Look
                )
            {
                return Err("网页已进入保护状态，未保留此操作的结果".into());
            }
            let state = self.sites.live_mut(target);
            match pending.kind {
                ResultKind::Dark(enabled) => {
                    if value["dark"].as_bool() != Some(enabled) {
                        return Err("未收到网页暗色回执，请重试".into());
                    }
                    self.b.tab_mut(target.tab).ok_or("标签已关闭")?.act.dark = enabled;
                    Ok(if flag(&value["native"]) {
                        "此页已有暗色或系统对比度设置，保留原配色"
                    } else if enabled {
                        "已为此页开启网页暗色"
                    } else {
                        "已恢复网页原配色"
                    }
                    .into())
                }
                ResultKind::Permissions { origin, change } => {
                    state.settings = Some(privacy::Snapshot::read(value, &origin, change)?);
                    if change.is_some() {
                        for (other, live) in &mut self.sites.live {
                            if *other != target && target.environment == other.environment {
                                live.settings = None
                            }
                        }
                        Ok("权限已更新，刷新网页后核对".into())
                    } else {
                        Ok("已读取当前网站权限".into())
                    }
                }
                ResultKind::Pdf => Ok("PDF 已保存为新文件".into()),
                ResultKind::Fill => Ok("已填写登录表单，请核对后自行提交".into()),
                ResultKind::ClearCurrent => Ok("本站清理已完成，刷新页面后核对".into()),
                ResultKind::Pick => {
                    let selected = string(&value["selector"]);
                    if !store::selector(&selected) {
                        return Err("未选中可隐藏的普通元素".into());
                    }
                    state.pick = Some(selected);
                    Ok("已选中，再开用户脚本可预览或隐藏".into())
                }
                ResultKind::Look => {
                    let count = number(&value["missing"]);
                    if count > 0 {
                        return Err(format!("{count} 条规则未命中，站点结构可能已改变"));
                    }
                    if !state.acknowledge_look(key, value["missing"].as_u64()) {
                        return Err("未收到本次排版的确认，请重新预览".into());
                    }
                    if number(&value["found"]) > 0 {
                        return Ok(format!("预览命中 {} 个元素", number(&value["found"])));
                    }
                    Ok("网页排版已更新".into())
                }
                ResultKind::MediaMark(expected) => {
                    state.update_media(&value);
                    let mark = state.player.mark(expected)?;
                    let origin = web_origin(self, target)?;
                    if media::key(&self.b.resolve(target)?.url) != expected {
                        return Err("页面已变化，未记录进度".into());
                    }
                    self.save_sites(
                        win,
                        target.environment,
                        Saved::Plain,
                        "已记下当前播放进度",
                        |book| {
                            book.site_mut(target.environment, &origin).bookmark = Some(mark);
                            Ok(())
                        },
                    )?;
                    Ok("正在保存本站最近一处播放进度".into())
                }
                ResultKind::Playback | ResultKind::Pip | ResultKind::Inspect => {
                    state.update_media(&value);
                    Ok("已更新此页媒体".into())
                }
                ResultKind::Script {
                    item,
                    binding,
                    hash,
                    base,
                    origin,
                    script,
                } => {
                    if !self
                        .sites
                        .book
                        .item(target.environment, item)
                        .is_some_and(|p| p.active.digest == hash && p.storage_key(&origin) == base)
                        || option_origin(self, target).as_deref() != Some(&origin)
                    {
                        return Err("脚本、原网站或授权已变化，未写入存储".into());
                    }
                    let proposed = if script {
                        offers::receive(self, target, key, item, binding, &value["offers"])?
                    } else {
                        Vec::new()
                    };
                    if script && value["storage"].is_object() {
                        if self.b.resolve(target)?.transient.is_some() {
                            return Err("查阅页不保留扩展或脚本存储".into());
                        }
                        if self.sites.stores.len() >= 32
                            || serde_json::to_vec(&value["storage"])
                                .map_or(true, |v| v.len() > rules::MAX_STORE)
                        {
                            return Err("独立存储超过上限，原值保留".into());
                        }
                        self.sites.stores.push_back(StorageUpdate {
                            manual: None,
                            env: target.environment,
                            item,
                            hash,
                            base,
                            origin,
                            value: value["storage"].clone(),
                        });
                    }
                    if !proposed.is_empty() {
                        let n = proposed.len();
                        self.sites.live_mut(target).offers.extend(proposed);
                        return Ok(format!("脚本有 {n} 条建议。两分钟内可在用户脚本面板核对"));
                    }
                    Ok(if script {
                        "代码已在本页独立环境运行"
                    } else {
                        "本页已应用样式"
                    }
                    .into())
                }
            }
        });
        let ok = outcome.is_ok();
        let msg = outcome.unwrap_or_else(|e| e);
        if let Some(owner) = owner {
            self.sites
                .live_mut(target)
                .results
                .insert(owner, (msg.clone(), ok));
        }
        if manual {
            self.notify(win, Notice::Message(msg))
        }
        self.repaint();
    }
}
