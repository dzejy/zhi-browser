use super::tabs::GroupOp;
use super::*;

impl Shell {
    pub fn map_only(&self) -> bool {
        self.stack.len() == 1
            && matches!(
                self.stack[0].what,
                Sheet::Map(_) | Sheet::Collections(TabSection::App(_))
            )
            && self.surfaces.map.is_some()
    }
    pub fn leave_map(&mut self) {
        if self.map_only() {
            self.surfaces.quiet = Some(self.stack[0].anchor.clone());
            self.stack.clear();
            self.ui_dirty = true;
        }
        self.surfaces.map_close = None;
        self.surfaces.map = None;
    }
    pub fn hover_map(&mut self, w: &Window, cx: &mut Cx) {
        if !self.surfaces.form.main()
            || self.pressed.is_some()
            || self.surfaces.overlay()
            || self.keyboard.is_some()
        {
            return;
        }
        if !w.is_window_active() && !cfg!(feature = "qa") {
            self.leave_map();
            return;
        }
        if !self.stack.is_empty() && !self.map_only() {
            return;
        }
        let point = self.mouse;
        if self.map_only() {
            let layer = &self.stack[0];
            let in_map = layer.bounds.pad(-6.).contains(point.0, point.1);
            let in_button = layer.fallback.pad(-2.).contains(point.0, point.1);
            if in_map || in_button {
                self.surfaces.map_close = None;
                return;
            }
            let last = self.surfaces.map_close.get_or_insert_with(Instant::now);
            if last.elapsed().as_millis() > 155 {
                self.leave_map();
                cx.notify()
            }
            return;
        }
        if self.surfaces.quiet.as_ref() != self.hover.as_ref().map(|m| &m.action) {
            self.surfaces.quiet = None
        }
        if self.surfaces.quiet.is_some() || self.hovered.elapsed() < Duration::from_millis(440) {
            return;
        }
        let Some(action) = self.hover.as_ref().map(|m| m.action.clone()) else {
            return;
        };
        let (id, sheet) = match action {
            Intent::Space(id) => (id, Sheet::Map(id)),
            Intent::Choose(tid) => {
                let c = self.shared.borrow();
                if !self.previewable(&c.b, tid) {
                    return;
                }
                (self.ws, Sheet::Collections(TabSection::App(tid)))
            }
            _ => return,
        };
        let Some(hit) = self
            .hits
            .iter()
            .find(|h| h.action == action && h.depth == 0 && h.r.contains(point.0, point.1))
        else {
            return;
        };
        let anchor = hit.r;
        let shared = self.shared.clone();
        let c = shared.borrow();
        if c.b.space(id).is_none_or(|s| s.window != self.id) {
            return;
        }
        let Some(t) = c.b.current(id) else { return };
        self.stack
            .push(Layer::new(sheet, action, anchor, t.target(), None));
        self.surfaces.map = Some((id, anchor, Instant::now()));
        self.surfaces.map_close = None;
        self.ui_dirty = true;
        cx.notify()
    }
    fn previewable(&self, b: &Browser, id: Id) -> bool {
        let Some(t) = b.tab(id) else { return false };
        t.workspace == self.ws
            && t.tier == Tier::Favorite
            && t.transient.is_none()
            && !b.private(id)
            && b.current(self.ws).is_some_and(|v| {
                v.environment == t.environment && v.workspace == self.ws && !v.act.restricted
            })
    }
    pub fn app_preview(&self, c: &Core, id: Id, m: &mut Panel) {
        let b = &c.b;
        if !self.previewable(b, id) {
            m.label("当前身份下不显示预览");
            return;
        }
        let t = b.tab(id).unwrap();
        let safe = |t: &Tab| {
            !t.act.restricted
                && !t.act.dirty
                && !t.act.controlled
                && !t.act.streaming
                && t.act.life != Life::Sleeping
                && !t.internal()
        };
        m.badge = b.identity_label(t.environment);
        if !safe(t) {
            m.label("页面已休眠或受保护，已隐藏预览");
            return;
        }
        let lumen = b.prefs.style == crate::prefs::Style::Lumen;
        m.status(t.display(), Tone::Accent);
        m.keys([
            ("切到应用", key(Op::Group(GroupOp::Favorite(id))), true),
            ("标签操作", Intent::Show(Sheet::Tab(id)), false),
        ]);
        let host = navigation::host(&t.url);
        if host.is_empty() {
            return;
        }
        let mut pages = b
            .in_space(self.ws)
            .filter(|p| {
                p.id != id
                    && p.environment == t.environment
                    && safe(p)
                    && navigation::host(&p.url) == host
            })
            .collect::<Vec<_>>();
        pages.sort_by_key(|p| std::cmp::Reverse(p.last_used));
        if !pages.is_empty() {
            m.section("本站最近标签")
        }
        for (i, p) in pages.iter().take(5).enumerate() {
            let icon = if lumen {
                if p.act.playing {
                    "♫".to_owned()
                } else {
                    "↗".to_owned()
                }
            } else {
                format!("{:02}", i + 1)
            };
            m.button(
                &icon,
                p.display(),
                if p.act.playing { "播放中" } else { "切换" },
                key(Op::Group(GroupOp::Jump(p.id))),
            );
        }
    }
    pub fn map_panel(&self, c: &Core, id: Id, m: &mut Panel) {
        let Some(space) = c.b.space(id) else {
            m.status("工作区已移动", Tone::Warn);
            return;
        };
        let Some(env) = c.b.env(space.environment) else {
            m.status("原环境不可用", Tone::Warn);
            return;
        };
        m.title = c.b.project_label(space.id);
        m.badge = if env.private {
            "临时".into()
        } else {
            format!("窗口 {}", space.window)
        };
        m.explain(c.b.project_label(space.id), Tone::Normal);
        m.status(
            format!("{} · {}", c.b.identity_label(env.id), env.label()),
            if env.ready() { Tone::Good } else { Tone::Warn },
        );
        m.label(c.route_brief(env));
        let items = c.b.in_space(id).collect::<Vec<_>>();
        let count = |f: fn(&Tab) -> bool| items.iter().filter(|v| f(v)).count();
        let total = items.len();
        let live = count(|t| t.live());
        let downloads = count(|t| t.act.transferring);
        let media = count(|t| t.act.playing || t.act.streaming || t.act.pip);
        let held = items
            .iter()
            .filter(|v| c.lab_holds(v.id) || v.act.controlled)
            .count();
        let pending = count(|t| t.act.dirty);
        let reclaim = items
            .iter()
            .filter(|v| c.b.safe_to_sleep(v.id).is_ok() && !c.lab_holds(v.id))
            .count();
        m.label(format!("{total} 页 · {live} 活跃 · {reclaim} 可休眠"));
        m.label(format!("媒体 {media}   传输 {downloads}   任务占用 {held}"));
        if pending > 0 {
            m.status(format!("{pending} 页有未提交的输入"), Tone::Warn)
        }
        m.label(c.workspace_memory(id));
        m.keys([
            ("进入", Intent::Space(id), id == self.ws),
            ("管理", Intent::Show(Sheet::Space(id)), false),
        ]);
        m.button(
            "◇",
            "确认与更换线路",
            env.label(),
            Intent::Show(Sheet::Route(space.environment)),
        );
        m.keys([
            ("独立窗口", Intent::SpaceWindow(id), false),
            ("休眠空闲页", key(Op::Hibernate(id)), false),
        ]);
    }
    pub fn map_action(
        &mut self,
        c: &mut Core,
        a: Op,
        r: Rect,
        _d: u8,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        match a {
            Op::PreviousSpace => {
                let id = self.surfaces.previous;
                if !c.b.space(id).is_some_and(|s| s.window == self.id) {
                    return Err("本窗口没有可返回的上一个工作区".into());
                }
                return self.execute(c, Intent::Switch(id), r, 0, w, cx);
            }
            Op::Hibernate(id) => {
                let list =
                    c.b.in_space(id)
                        .filter(|t| c.b.safe_to_sleep(t.id).is_ok() && !c.lab_holds(t.id))
                        .map(|t| t.id)
                        .collect::<Vec<_>>();
                let mut started = 0;
                for tab in list {
                    if c.sleep(tab).is_ok() {
                        started += 1
                    }
                }
                self.say(if started == 0 {
                    "没有可安全休眠的页面".into()
                } else {
                    format!("正在由网页内核复核 {started} 个空闲页")
                });
                self.stack.clear()
            }
            Op::DuplicateSpace(id) => {
                let src = c.b.space(id).ok_or("原工作区已关闭")?.clone();
                let name = format!("{} · 副本", src.name.chars().take(68).collect::<String>());
                // Start paused so a copied strict layout cannot silently leak
                // a first request. Credentials, session, providers and user
                // content are never copied to the new environment.
                let created =
                    c.b.space_create(&name, NewIdentity::Independent, "pause".into())?;
                let target = c.b.space_mut(created).unwrap();
                target.layout = src.layout;
                target.color = src.color;
                target.icon = src.icon;
                target.window = self.id;
                self.surfaces.previous = self.ws;
                self.ws = created;
                self.stack.clear();
                self.say("已复制外观与布局。新身份暂停联网，请选择所需线路")
            }
            _ => return Err("工作区操作已过期".into()),
        }
        c.changed();
        Ok(())
    }
    pub fn switch_project(
        &mut self,
        c: &mut Core,
        requested: Id,
        again: bool,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let id = if requested == self.ws
            && again
            && c.b.prefs.hands.prior_space
            && c.b
                .space(self.surfaces.previous)
                .is_some_and(|v| v.window == self.id)
        {
            self.surfaces.previous
        } else {
            requested
        };
        let target = c.b.space(id).ok_or("工作区已移除")?;
        if target.window != self.id {
            let win = target.window;
            c.notify(win, Notice::Switch(id));
            self.stack.clear();
            return Ok(());
        }
        let active = target.active;
        if id == self.ws {
            self.stack.clear();
            self.surfaces.quiet = Some(Intent::Space(id));
            return Ok(());
        }
        if self.surfaces.overlay() {
            return Err("请先收回或转存当前临时查阅页".into());
        }
        self.surfaces.focus_history.insert(
            self.ws,
            (
                self.web_focus,
                self.focused(w, cx)
                    .filter(|v| matches!(v, Field::Search | Field::Address | Field::Home)),
            ),
        );
        self.surfaces.previous = self.ws;
        self.ws = id;
        c.b.switch(id)?;
        self.stack.clear();
        self.for_shell(w, cx);
        self.surfaces.quiet = Some(Intent::Space(id));
        if let Some(l) = &mut self.surfaces.lens {
            l.active = false
        }
        if let Some((web, field)) = self.surfaces.focus_history.get(&id).copied() {
            if web {
                self.to_page = Some(active)
            } else {
                self.pending_focus = field
            }
        } else {
            self.to_page = Some(active)
        }
        self.home.focus = false;
        self.home.scroll = 0.;
        c.changed();
        Ok(())
    }
}
