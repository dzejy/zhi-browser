//! A separate, explicitly opened local extension surface. The only mutable
//! result is this installation's storage for the exact opening website.
use super::*;

pub(super) struct Session {
    window: Id,
    target: Target,
    item: Id,
    origin: Option<String>,
    hash: String,
    generation: u64,
    base: Option<String>,
    started: Instant,
    ready: bool,
    checked: Instant,
}
impl Session {
    fn current(&self, c: &Core) -> bool {
        let t = self.target;
        normal(c, t.environment).is_ok()
            && c.b.resolve(t).is_ok_and(|page| {
                page.transient.is_none() && !page.act.controlled && !page.act.restricted
            })
            && option_origin(c, t) == self.origin
            && c.sites
                .book
                .item(t.environment, self.item)
                .is_some_and(|p| {
                    p.active.digest == self.hash
                        && p.generation == self.generation
                        && self.base.as_ref().is_none_or(|key| {
                            self.origin
                                .as_ref()
                                .is_some_and(|o| p.storage_key(o) == *key)
                        })
                })
    }
}

impl Core {
    pub(super) fn site_addon(
        &mut self,
        window: Id,
        owner: isize,
        t: Target,
        item: Id,
        options: bool,
    ) -> Fallible {
        normal(self, t.environment)?;
        let tab = self.b.resolve(t)?;
        if tab.transient.is_some() {
            return Err("请将查阅页转为标签后再打开扩展".into());
        }
        if tab.act.controlled {
            return Err("请先取回网页控制，再打开扩展".into());
        }
        if tab.act.restricted {
            return Err("当前网页已进入保护状态，请从普通页面打开扩展".into());
        }
        if self.sites.addons.len() >= 4 {
            return Err("请先关闭一个扩展面板".into());
        }
        if self
            .sites
            .addons
            .values()
            .any(|s| s.target.environment == t.environment && s.item == item)
        {
            return Err("此扩展已有打开的面板，请先返回原面板".into());
        }
        let request = self.ticket();
        let install = self
            .sites
            .book
            .item(t.environment, item)
            .ok_or("扩展已移除")?;
        let bundle = &install.active;
        if !bundle.verify() || !bundle.blocked.is_empty() {
            return Err("扩展权限或内容校验失败".into());
        }
        let addon = bundle.addon.as_ref().ok_or("此项没有可用的扩展面板")?;
        let panel = if options {
            &addon.options
        } else {
            &addon.popup
        };
        let panel = panel.as_ref().ok_or("此项没有对应的扩展页面")?;
        let origin = option_origin(self, t);
        let scope = origin
            .as_deref()
            .filter(|_| bundle.grants.iter().any(|s| s == "storage"));
        let base = scope.map(|site| install.storage_key(site));
        let values = scope
            .and_then(|site| install.store.get(site))
            .cloned()
            .unwrap_or_else(|| serde_json::json!({}));
        self.host.send(Command::Addon {
            request,
            parent: owner,
            options,
            elegant: self.b.look(t.workspace).style == Style::Elegant,
            persist: base.is_some(),
            extension_id: bundle
                .signature
                .as_ref()
                .map_or_else(|| format!("local-{item}"), |s| s.id.clone()),
            html: panel.html.clone(),
            files: panel.files.clone(),
            worker: addon.worker.clone(),
            manifest: bundle.manifest.clone().ok_or("缺少扩展清单")?,
            messages: bundle.messages.clone(),
            values,
        })?;
        let started = Instant::now();
        self.sites.addons.insert(
            request,
            Session {
                window,
                target: t,
                item,
                origin,
                hash: bundle.digest.clone(),
                generation: install.generation,
                base,
                started,
                ready: false,
                checked: started,
            },
        );
        Ok(())
    }
    pub(super) fn site_addon_poll(&mut self) {
        if self.sites.addons.is_empty() {
            return;
        }
        let ids = self
            .sites
            .addons
            .iter()
            .filter_map(|(&id, state)| {
                (state.checked.elapsed() >= Duration::from_millis(400)).then_some(id)
            })
            .collect::<Vec<_>>();
        for request in ids {
            let Some(mut state) = self.sites.addons.remove(&request) else {
                continue;
            };
            if !state.current(self)
                || (!state.ready && state.started.elapsed() > Duration::from_secs(40))
            {
                let _ = self.host.send(Command::CloseAddon { request });
                self.error(
                    state.window,
                    "扩展面板超时或原页面、授权、存储已改变，未写入设置",
                );
                continue;
            }
            state.checked = Instant::now();
            self.sites.addons.insert(request, state);
        }
    }
    pub(super) fn site_addon_event(&mut self, event: &Event) -> bool {
        if !matches!(
            event.kind.as_str(),
            "addon_ready" | "addon_state" | "addon_result" | "error"
        ) {
            return false;
        }
        let request = event.request;
        let Some(mut state) = self.sites.addons.remove(&request) else {
            return false;
        };
        if event.kind == "error" {
            self.error(state.window, string(&event.data["message"]));
        } else if event.kind == "addon_state" {
            if !flag(&event.data["ok"]) {
                self.error(
                    state.window,
                    "此扩展的面板或工作线程需要未支持的功能，原设置已保留",
                )
            }
            self.sites.addons.insert(request, state);
        } else if event.kind == "addon_ready" {
            if !state.current(self) {
                let _ = self.host.send(Command::CloseAddon { request });
                self.error(state.window, "原网页或扩展已改变，面板已取消");
            } else {
                state.ready = true;
                self.sites.addons.insert(request, state);
            }
        } else if flag(&event.data["saved"]) {
            let values = &event.data["values"];
            if !state.ready || !state.current(self) {
                self.error(state.window, "原网页或扩展已有变化，未保存过期设置");
            } else if !values.is_object()
                || self.sites.stores.len() >= 32
                || serde_json::to_vec(values).map_or(true, |v| v.len() > rules::MAX_STORE)
            {
                self.error(state.window, "扩展返回的内容过多或格式有误，未保存");
            } else if let (Some(base), Some(origin)) = (state.base, state.origin) {
                self.sites.stores.push_back(StorageUpdate {
                    manual: Some(state.window),
                    env: state.target.environment,
                    item: state.item,
                    hash: state.hash,
                    base,
                    origin,
                    value: values.clone(),
                });
            }
        }
        true
    }
}
