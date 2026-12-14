use super::*;
impl Core {
    /// A fresh local page has no network work. Keep Direct dormant until
    /// navigation, explicit route use, or a previously opted-in consumer.
    pub fn needs_context(&self, page: &Tab) -> bool {
        if !matches!(page.url.as_str(), crate::navigation::HOME | "zhi://blank") {
            return true;
        }
        let Some(e) = self.b.env(page.environment) else {
            return false;
        };
        !matches!(e.binding.choice, Choice::Direct | Choice::System)
            || e.binding.startup
            || e.binding.temporary_until != 0
            || self.b.prefs.lookup.endpoint.is_some()
            || self
                .b
                .network
                .sources
                .iter()
                .any(|s| s.enabled && s.automatic && s.scope == e.id)
    }
    pub fn ensure_network(&mut self, env: Id) {
        if self.shutting_down || self.life.offline() || self.net.phase(env) != Phase::Idle {
            return;
        }
        let Some(e) = self.b.env(env) else { return };
        if e.binding.choice == Choice::Pause && e.binding.temporary_until == 0 {
            self.net
                .live
                .entry(env)
                .or_default()
                .mark(Phase::Paused, "已暂停联网");
            self.b.env_mut(env).unwrap().status = "已暂停联网，选择线路后可恢复".into();
            return;
        }
        if let Err(err) = self.rebind(env) {
            self.route_failed(env, err)
        }
    }
    fn prepare_wire(&mut self, env: Id, address: String, phase: Phase) -> Fallible {
        if self.life.offline() && address != "pause" {
            return Err("系统会话暂停中".into());
        }
        self.prepare_context(env, address, phase, false)
    }
    fn prepare_context(
        &mut self,
        env: Id,
        address: String,
        phase: Phase,
        keep_transfer: bool,
    ) -> Fallible {
        let e = self.b.env_mut(env).ok_or("浏览环境已关闭")?;
        let private = e.private;
        let revision = e.select(address.clone())?;
        let expires = e.binding.temporary_until;
        self.net.sockets.remove(&env);
        let windows = (e.binding.choice == Choice::System && !matches!(address.as_str(), "" | "pause"))
            .then(|| self.net.system_settings(e)
                .cloned().ok_or("Windows 代理设置已变化，请重新核对")).transpose()?;
        let web_bypass = windows.as_ref().map_or_else(String::new, system::Settings::web_bypass);
        let socket_port = if address == "pause" {
            0
        } else {
            let socket = sockets::Gate::bind(&self.tasks, revision, &address, expires, windows)
                .map_err(|_| "无法建立当前环境的长连接保护，保持暂停")?;
            let port = socket.port;
            self.net.sockets.insert(env, socket);
            port
        };
        self.net
            .live
            .entry(env)
            .or_default()
            .mark(phase, phase.text());
        if !keep_transfer {
            self.transfer_route(env)
        }
        self.host.send(Command::Prepare {
            env,
            private,
            revision,
            proxy: address,
            web_bypass,
            socket_port,
        })?;
        let first = self.routes.insert(env);
        if first {
            self.apply_filter(env)?
        }
        self.changed();
        Ok(())
    }
    pub(super) fn rebind(&mut self, env: Id) -> Fallible {
        if self.life.offline() {
            return Err("系统会话暂停中".into());
        }
        if let Some(e) = self.b.env_mut(env) {
            e.binding.expire_if_due(now());
        }
        let e = self.b.env(env).ok_or("原环境不存在")?;
        let choice = e.binding.choice.clone();
        let before = if e.ready() {
            e.label().to_owned()
        } else {
            String::new()
        };
        if !choice.validate() {
            return Err("线路标识无效".into());
        }
        self.net.stop_env(env);
        // Invalidate the old dispatch capabilities before accepting work on the
        // new route. Late replies cannot release the fence of a later revision.
        let pages = self
            .b
            .tabs
            .iter()
            .filter(|t| t.environment == env)
            .map(|t| t.id)
            .collect::<Vec<_>>();
        for id in pages {
            self.grant_end(id)
        }
        self.lab_revoke_environment(env);
        let key = self.ticket();
        let state = self.net.live.entry(env).or_default();
        state.key = key;
        state.stop = Cancel::default();
        state.health = Health::default();
        state.exit = None;
        state.reason.clear();
        state.before = before;
        if self.routes.contains(&env) || choice != Choice::Direct {
            self.prepare_wire(env, "pause".into(), Phase::Quiescing)
        } else {
            self.prepare_wire(env, "".into(), Phase::Waiting)
        }
    }
    fn expired_route(&mut self, env: Id) -> bool {
        if !self
            .b
            .env_mut(env)
            .is_some_and(|e| e.binding.expire_if_due(now()))
        {
            return false;
        }
        if let Err(err) = self.rebind(env) {
            self.route_failed(env, err)
        }
        true
    }
    fn start_route(&mut self, env: Id) -> Fallible {
        if self.life.offline() || self.expired_route(env) {
            return Ok(());
        }
        let e = self.b.env(env).ok_or("原环境不存在")?;
        let choice = &e.binding.choice;
        if choice == &Choice::Direct {
            return self.prepare_wire(env, String::new(), Phase::Waiting);
        }
        if choice == &Choice::Pause {
            self.net
                .live
                .entry(env)
                .or_default()
                .mark(Phase::Paused, "已暂停联网");
            self.b.env_mut(env).unwrap().status = "当前环境已暂停，其他环境保持原状".into();
            self.changed();
            return Ok(());
        }
        let work = if choice == &Choice::System {
            self.net.watch_windows()?;
            match &self.net.windows {
                None => {
                    self.net.live.entry(env).or_default().mark(Phase::Starting, "正在读取 Windows 代理设置");
                    return Ok(());
                }
                Some(Err(error)) => return Err(error.clone()),
                Some(Ok(cfg)) if cfg.address.is_empty() => {
                    return self.prepare_wire(env, String::new(), Phase::Waiting);
                }
                Some(Ok(cfg)) => Work::Local(cfg.address.clone()),
            }
        } else if e.binding.managed() {
            let src = self.b.network.source(choice).cloned();
            if src.is_none() && !matches!(choice, Choice::Local(_)) {
                return Err("原节点已停用或消失，请选新线路或回退订阅".into());
            }
            Work::Service {
                plan: e.binding.clone(),
                src: src.map(Box::new),
            }
        } else if let Choice::Local(address) = choice {
            Work::Local(address.clone())
        } else {
            return Err("无效的线路选择".into());
        };
        let root = self.root.clone();
        let state = self.net.live.entry(env).or_default();
        state.mark(Phase::Starting, "旧连接已关闭，正在核对新线路");
        let (key, cancel) = (state.key, state.stop.clone());
        self.b.env_mut(env).unwrap().status = "旧连接已关闭，等待本机线路".into();
        self.net.spawn(move |tx| {
            let result = service::serve(root, env, key, work, cancel.clone(), &tx);
            if let Err(e) = result
                && !cancel.stopped()
            {
                let _ = tx.send(Signal::Listener(env, key, Err(e)));
            }
        })?;
        self.repaint();
        Ok(())
    }

    pub(super) fn route_failed(&mut self, env: Id, message: String) {
        if self.b.env(env).is_none() {
            return;
        }
        self.net.stop_env(env);
        let key = self.ticket();
        let s = self.net.live.entry(env).or_default();
        s.key = key;
        s.reason = message.clone();
        s.health = Health::default();
        s.exit = None;
        s.mark(Phase::Fault, &message);
        let message = if message.trim().is_empty() {
            "线路未完成核对，请重试。".to_owned()
        } else {
            message
        };
        let pages = self
            .b
            .tabs
            .iter()
            .filter(|t| t.environment == env)
            .map(|t| t.id)
            .collect::<Vec<_>>();
        for id in pages {
            self.grant_end(id)
        }
        self.lab_revoke_environment(env);
        let e = self.b.env_mut(env).unwrap();
        let revision = e.select("pause".into()).expect("blocked mode");
        e.status = message;
        let private = e.private;
        self.transfer_route(env);
        if self.routes.contains(&env)
            && let Err(e) = self.host.send(Command::Prepare {
                env,
                private,
                revision,
                proxy: "pause".into(),
                socket_port: 0,
                web_bypass: String::new(),
            })
        {
            self.b.env_mut(env).unwrap().status = format!("本地已阻止新操作，内核未确认停线。{e}");
        }
        self.changed()
    }
    pub fn on_route(&mut self, ev: &Event) {
        let env = ev.env;
        let data = &ev.data;
        if self.life.offline() || self.expired_route(env) {
            return;
        }
        let (revision, proxy) = (number(&data["revision"]), string(&data["proxy"]));
        let Some(e) = self.b.env(env) else { return };
        if e.revision != revision || e.proxy != proxy {
            return;
        }
        let phase = self.net.phase(env);
        if !matches!(phase, Phase::Waiting | Phase::Quiescing) {
            return;
        }
        let ready = flag(&data["ready"]);
        if !flag(&data["applied"]) || ready != (proxy != "pause") {
            self.route_failed(env, string(&data["message"]));
            return;
        }
        if ready
            && !self
                .net
                .sockets
                .get(&env)
                .is_some_and(|s| s.apply(revision, number(&data["socket_port"])))
        {
            self.route_failed(env, "长连接路径尚未核对，当前环境已暂停".into());
            return;
        }
        let catalog_name = self.b.network.label(e, &e.binding.choice);
        let e = self.b.env_mut(env).unwrap();
        if !e.confirm(revision, &proxy, ready, string(&data["message"])) {
            return;
        }
        if phase == Phase::Quiescing {
            if let Err(err) = self.start_route(env) {
                self.route_failed(env, err)
            }
            return;
        }
        e.verified_name = catalog_name;
        let recent = e.binding.choice.key();
        if !recent.is_empty() {
            e.binding.recent.retain(|v| v != &recent);
            e.binding.recent.insert(0, recent);
            e.binding.recent.truncate(14);
        }
        self.net
            .live
            .entry(env)
            .or_default()
            .mark(Phase::Ready, "线路配置和旧连接关闭均已确认");
        self.transfer_route(env);
        self.changed()
    }
    pub fn network_waiting(&self, env: Id) -> bool {
        self.net.phase(env).pending()
    }
    pub fn network_poll(&mut self) {
        let clock = now();
        let due = self
            .b
            .environments
            .iter()
            .filter(|e| e.binding.temporary_until != 0 && clock >= e.binding.temporary_until)
            .map(|e| e.id)
            .collect::<Vec<_>>();
        for env in due {
            self.expired_route(env);
        }
        let failed = self
            .net
            .sockets
            .iter()
            .filter_map(|(&id, s)| s.failed().then_some(id))
            .collect::<Vec<_>>();
        for env in failed {
            if !self.expired_route(env) {
                self.route_failed(env, "当前环境的长连接保护已停止，请重新核对线路".into())
            }
        }
        for _ in 0..48 {
            let Ok(event) = self.net.rx.try_recv() else {
                break;
            };
            match event {
                Signal::Windows(settings) => {
                    let first = self.net.windows.replace(settings).is_none();
                    if self.life.offline() || self.shutting_down { continue; }
                    let ids = self.b.environments.iter()
                        .filter(|e| e.binding.choice == Choice::System)
                        .map(|e| (e.id, self.net.phase(e.id))).collect::<Vec<_>>();
                    for (env, phase) in ids {
                        let result = match phase {
                            Phase::Starting if first => self.start_route(env),
                            Phase::Waiting | Phase::Starting | Phase::Ready | Phase::Fault => self.rebind(env),
                            // A quiescing route picks up the latest settings on acknowledgement.
                            _ => continue,
                        };
                        if let Err(error) = result { self.route_failed(env, error); }
                    }
                }
                Signal::Listener(env, key, result) => {
                    if self.expired_route(env) {
                        continue;
                    }
                    let Some(state) = self
                        .net
                        .live
                        .get_mut(&env)
                        .filter(|s| s.key == key && !s.stop.stopped())
                    else {
                        continue;
                    };
                    match result {
                        Ok((proxy, health)) if state.phase == Phase::Starting => {
                            state.health = health;
                            if let Err(e) = self.prepare_wire(env, proxy, Phase::Waiting) {
                                self.route_failed(env, e)
                            }
                        }
                        Err(e) => self.route_failed(env, e),
                        _ => {}
                    }
                }
                Signal::Alive(env, key, info) => {
                    if let Some(s) = self
                        .net
                        .live
                        .get_mut(&env)
                        .filter(|s| s.key == key && !s.stop.stopped())
                    {
                        s.health = info;
                        self.repaint()
                    }
                }
                other => self.network_reply(other),
            }
        }
        if self.net.last_motion.elapsed() < Duration::from_millis(710) {
            return;
        }
        let clock = now();
        let wake = clock.saturating_sub(self.net.last_tick) > 35_000
            || self.net.last_motion.elapsed().as_secs() > 35;
        self.net.last_tick = clock;
        self.net.last_motion = Instant::now();
        let mut redo = vec![];
        let mut late = vec![];
        for e in &mut self.b.environments {
            let id = e.id;
            let phase = self.net.phase(id);
            if (e.binding.startup && phase == Phase::Idle)
                || (wake && (phase == Phase::Ready || phase.pending()))
            {
                redo.push(id)
            } else if phase.pending() && self.net.live[&id].start.elapsed().as_secs() > 24 {
                late.push(id)
            }
        }
        for id in late {
            self.route_failed(id, "等待确认超时，请检查连接后重试".into())
        }
        for id in redo {
            if let Err(e) = self.rebind(id) {
                self.route_failed(id, e)
            }
        }
        self.network_housekeeping(clock)
    }
}

impl Core {
    pub fn sleep_routes(&mut self, keep: &HashSet<Id>) {
        for env in self.routes.iter().copied().collect::<Vec<_>>() {
            let Some(e) = self.b.env(env) else { continue };
            // The independent downloader already holds its verified binding.
            // CEF must always lose its route, including native downloads.
            let retain =
                keep.contains(&env) && !e.private && e.ready() && e.binding.temporary_until == 0;
            if !retain {
                self.net.stop_env(env)
            }
            if let Err(e) = self.prepare_context(env, "pause".into(), Phase::Paused, retain) {
                self.route_failed(env, e)
            }
        }
    }
    pub fn wake_routes(&mut self) {
        self.net.last_tick = now();
        self.net.last_motion = Instant::now();
        for env in self.routes.iter().copied().collect::<Vec<_>>() {
            if self.b.env(env).is_none() {
                continue;
            }
            if let Err(e) = self.rebind(env) {
                self.route_failed(env, e)
            }
        }
    }
}
