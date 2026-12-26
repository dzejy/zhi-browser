use super::*;
impl Core {
    fn operation(&mut self, window: Id, env: Id, kind: OperationKind) -> Fallible<(Id, Cancel)> {
        if self.net.pending.len() >= 8 {
            return Err("暂时有过多检测或订阅操作".into());
        }
        if self
            .net
            .pending
            .values()
            .any(|v| v.env == env && !v.stop.stopped())
        {
            return Err("请等待此环境的上一次网络操作，或先取消".into());
        }
        let revision = self.b.env(env).ok_or("环境已关闭")?.revision;
        let stop = Cancel::default();
        let op = self.ticket();
        self.net.pending.insert(
            op,
            Operation {
                env,
                window,
                revision,
                kind,
                stop: stop.clone(),
                started: Instant::now(),
            },
        );
        self.net.status.remove(&env);
        self.repaint();
        Ok((op, stop))
    }
    fn operation_job(
        &mut self,
        op: Id,
        job: impl FnOnce(mpsc::Sender<Signal>) + Send + 'static,
    ) -> Fallible {
        if let Err(err) = self.net.spawn(job) {
            self.net.pending.remove(&op);
            return Err(err);
        }
        Ok(())
    }
    pub(super) fn net_import(
        &mut self,
        win: Id,
        env: Id,
        request: source::Input,
        name: String,
        existing: Option<Id>,
    ) -> Fallible {
        let e = self.b.env(env).ok_or("目标环境已关闭")?;
        if e.private {
            return Err("临时身份不保存订阅".into());
        }
        if !source::displayable(&name) {
            return Err("请使用简明的订阅别名，不含链接、凭据与控制字符".into());
        }
        if existing.is_none() && self.b.network.sources.len() >= 32 {
            return Err("最多保留 32 份订阅".into());
        }
        if !matches!(request, source::Input::FromFile(_)) && !e.ready() {
            return Err("请先确认订阅更新使用的网络环境".into());
        }
        if self
            .b
            .network
            .sources
            .iter()
            .any(|s| s.name == name && Some(s.id) != existing)
        {
            return Err("已有同名订阅，请另设别名".into());
        }
        let proxy = e.proxy.clone();
        let windows = self.net.system_settings(e).cloned();
        let id = existing.unwrap_or_else(|| self.b.allocate());
        let original = self
            .b
            .network
            .sources
            .iter()
            .find(|s| s.id == id)
            .map(|s| s.current.revision.clone());
        if self
            .net
            .pending
            .values()
            .any(|v| matches!(v.kind,OperationKind::Import{source,..} if source==id))
        {
            return Err("这份订阅正在更新".into());
        }
        let (op, stop) = self.operation(
            win,
            env,
            OperationKind::Import {
                source: id,
                name,
                original,
            },
        )?;
        let root = self.root.clone();
        self.operation_job(op, move |tx| {
            let result = source::import(&root, id, &proxy, windows.as_ref(), request, &stop);
            let _ = tx.send(Signal::Imported(op, result));
        })
    }
    pub(super) fn net_measure(&mut self, win: Id, env: Id, choices: Vec<Choice>) -> Fallible {
        let e = self.b.env(env).ok_or("目标环境已关闭")?;
        let mut local = vec![];
        let mut batches = HashMap::<Id, Vec<Id>>::new();
        let mut seen = HashSet::new();
        for v in choices {
            if !seen.insert(v.key()) {
                continue;
            }
            match v {
                Choice::Local(a) if valid_route(&a) => local.push(a),
                Choice::Node(k) => {
                    let (s, _) = self.b.network.leaf(k).ok_or("节点已变化，请重新核对")?;
                    batches.entry(s.id).or_default().push(k)
                }
                _ => {}
            }
        }
        let total = local.len() + batches.values().map(Vec::len).sum::<usize>();
        if total == 0 {
            return Err("没有可检测的节点".into());
        }
        let endpoint = e.binding.check_url.clone();
        if !batches.is_empty() && !probe_url(&endpoint) {
            return Err("请在诊断中指定健康检查地址，才可经订阅节点测速".into());
        }
        let sources = self
            .b
            .network
            .available()
            .filter_map(|s| batches.remove(&s.id).map(|v| (s.clone(), v)))
            .collect();
        let root = self.root.clone();
        let (op, stop) = self.operation(win, env, OperationKind::Measure { total, done: 0 })?;
        self.operation_job(op, move |tx| {
            let result = service::test_nodes(&root, op, &stop, &tx, &endpoint, local, sources);
            let _ = tx.send(Signal::Finished(op, result));
        })
    }
    pub(super) fn net_exit(&mut self, win: Id, env: Id, url: String) -> Fallible {
        let e = self
            .b
            .env(env)
            .filter(|v| v.ready())
            .ok_or("请先核对当前线路")?;
        if !probe_url(&url) {
            return Err("请输入返回 IP 的 HTTPS 地址，不含身份和查询参数".into());
        }
        let proxy = e.proxy.clone();
        let windows = self.net.system_settings(e).cloned();
        let (op, stop) = self.operation(win, env, OperationKind::Exit)?;
        self.operation_job(op, move |tx| {
            let result = (|| -> Fallible<String> {
                stop.check()?;
                let bytes = source::fetch(&proxy, windows.as_ref(), &url, 2048)?;
                stop.check()?;
                let text = std::str::from_utf8(&bytes)
                    .map_err(|_| "检测响应不是文字")?
                    .trim();
                let data = serde_json::from_str::<serde_json::Value>(text).unwrap_or_default();
                let ip = data["ip"]
                    .as_str()
                    .unwrap_or(text)
                    .parse::<std::net::IpAddr>()
                    .map_err(|_| "检测端未返回可识别的 IP 地址")?;
                Ok(format!("{} · {ip}", navigation::host(&url)))
            })();
            let _ = tx.send(Signal::Exit(op, result));
        })
    }
    pub(super) fn net_modify(
        &mut self,
        id: Id,
        change: impl FnOnce(&mut Source) -> Fallible,
    ) -> Fallible {
        let mut version = self.b.network.clone();
        let source = version
            .sources
            .iter_mut()
            .find(|s| s.id == id)
            .ok_or("原来源已移除")?;
        change(source)?;
        self.commit_sources(version, id)
    }
    pub(super) fn commit_sources(&mut self, catalog: Catalog, id: Id) -> Fallible {
        catalog.validate()?;
        let before = self.b.network.sources.iter().find(|s| s.id == id);
        let after = catalog.sources.iter().find(|s| s.id == id);
        let stamp = |v: &Source| (v.current.revision.clone(), v.enabled);
        let restart = before.map(stamp) != after.map(stamp);
        let mut touched = vec![];
        if let Some(prior) = before {
            for old in std::iter::once(&prior.current).chain(&prior.prior) {
                if !after.is_some_and(|s| {
                    s.current.revision == old.revision
                        || s.prior.as_ref().is_some_and(|r| r.revision == old.revision)
                }) {
                    self.net.retired.push(Retire {
                        after: self.version + 1,
                        id,
                        edition: old.clone(),
                    });
                }
            }
        }
        if restart {
            for e in &self.b.environments {
                let origin = |c: &Catalog| c.source(&e.binding.choice).is_some_and(|s| s.id == id);
                if (origin(&self.b.network) || origin(&catalog))
                    && self.net.phase(e.id) != Phase::Idle
                {
                    touched.push(e.id);
                }
            }
        }
        self.b.network = catalog;
        self.changed();
        for env in touched {
            if let Err(err) = self.rebind(env) {
                self.route_failed(env, err)
            }
        }
        self.flush()
    }
    pub(super) fn network_reply(&mut self, msg: Signal) {
        let op = match &msg {
            Signal::StorageWarning => {
                self.error(0, "旧订阅的受保护副本清理未完成，稍后重试");
                return;
            }
            Signal::Timing(id, key, ms) => {
                if let Some(job) = self.net.pending.get_mut(id)
                    && !job.stop.stopped()
                    && self
                        .b
                        .env(job.env)
                        .is_some_and(|e| e.revision == job.revision)
                {
                    if let OperationKind::Measure { done, .. } = &mut job.kind {
                        *done += 1
                    }
                    self.net
                        .live
                        .entry(job.env)
                        .or_default()
                        .probes
                        .insert(key.clone(), (*ms, now()));
                    self.repaint()
                }
                return;
            }
            Signal::Imported(id, _) | Signal::Finished(id, _) | Signal::Exit(id, _) => *id,
            _ => return,
        };
        let Some(job) = self.net.pending.remove(&op) else {
            return;
        };
        let env = job.env;
        let current =
            !job.stop.stopped() && self.b.env(env).is_some_and(|e| e.revision == job.revision);
        let report = (|| -> Fallible<String> {
            if let (
                Signal::Imported(_, Ok(edition)),
                OperationKind::Import {
                    source,
                    original,
                    name,
                },
            ) = (&msg, &job.kind)
            {
                let mut catalog = self.b.network.clone();
                let source = *source;
                let old = catalog.sources.iter_mut().find(|s| s.id == source);
                if !current
                    || old.as_ref().map(|s| &s.current.revision) != original.as_ref()
                    || old.as_ref().is_some_and(|s| !s.enabled)
                {
                    self.net.retired.push(Retire {
                        after: self.durable,
                        id: source,
                        edition: edition.clone(),
                    });
                    return Err("更新期间线路或订阅已改变，保留原版本".into());
                }
                let mut removed = 0;
                if let Some(s) = old {
                    let keep = edition.nodes.iter().map(|n| n.id).collect::<HashSet<_>>();
                    removed = s
                        .current
                        .nodes
                        .iter()
                        .filter(|v| !keep.contains(&v.id))
                        .count();
                    s.prior = Some(std::mem::replace(&mut s.current, edition.clone()));
                } else {
                    catalog.sources.push(Source {
                        id: source,
                        name: name.clone(),
                        enabled: true,
                        automatic: false,
                        current: edition.clone(),
                        prior: None,
                        scope: env,
                    });
                }
                if let Err(e) = catalog.validate() {
                    self.net.retired.push(Retire {
                        after: self.durable,
                        id: source,
                        edition: edition.clone(),
                    });
                    return Err(e);
                }
                self.commit_sources(catalog, source)?;
                let mut summary = format!("已校验 {} 个节点", edition.nodes.len());
                if removed > 0 {
                    summary.push_str(&format!("，移除 {removed} 个"))
                }
                if edition.ignored > 0 {
                    summary.push_str(&format!("，跳过 {} 个不支持的条目", edition.ignored))
                }
                return Ok(summary);
            }
            if !current {
                return Err("检测取消或线路已变，未采用旧结果".into());
            }
            match msg {
                Signal::Exit(_, result) => {
                    let ip = result?;
                    self.net.live.entry(env).or_default().exit = Some((ip, now()));
                    Ok("出口实测完成，仅适用于本次检测服务".into())
                }
                Signal::Finished(_, result) => {
                    result?;
                    Ok("测速完成，可手动按延迟排序".into())
                }
                Signal::Imported(_, Err(e)) => {
                    if matches!(&job.kind, OperationKind::Import { original: Some(_), .. }) {
                        Err(format!("未替换原订阅。{e}"))
                    } else {
                        Err(format!("订阅导入失败。{e}"))
                    }
                }
                _ => Err("网络操作回执异常，需核对".into()),
            }
        })();
        let text = report.unwrap_or_else(|e| e);
        if self.b.env(env).is_some_and(|e| !e.private) {
            self.net.status.insert(env, text.clone());
        }
        if job.window > 0 {
            self.notify(job.window, crate::runtime::Notice::Message(text))
        }
        self.repaint()
    }
    pub(super) fn network_housekeeping(&mut self, clock: u64) {
        if let Some(index) = self
            .net
            .retired
            .iter()
            .position(|v| self.durable >= v.after)
        {
            let record = self.net.retired[index].edition.clone();
            let root = self.root.clone();
            let id = self.net.retired[index].id;
            if self
                .net
                .spawn(move |tx| {
                    if source::forget(&root, id, &record).is_err() {
                        let _ = tx.send(Signal::StorageWarning);
                    }
                })
                .is_ok()
            {
                self.net.retired.remove(index);
            }
        }
        if clock.saturating_sub(self.net.recheck) < 60000 {
            return;
        }
        self.net.recheck = clock;
        let item = self
            .b
            .network
            .available()
            .find(|s| {
                s.automatic
                    && s.current.remote
                    && self.b.env(s.scope).is_some_and(Environment::ready)
                    && clock.saturating_sub(s.current.created) > 24 * 3600 * 1000
                    && clock.saturating_sub(*self.net.last_refresh.get(&s.id).unwrap_or(&0))
                        > 3600 * 1000
            })
            .cloned();
        if let Some(item) = item {
            self.net.last_refresh.insert(item.id, clock);
            let scope = item.scope;
            if let Err(e) = self.net_import(
                0,
                scope,
                source::Input::Refresh(item.current),
                item.name,
                Some(item.id),
            ) {
                self.net.status.insert(scope, e);
            }
        }
    }
}
