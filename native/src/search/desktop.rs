use super::*;

impl Shell {
    pub fn desktop_open(
        &mut self,
        c: &mut Core,
        with_selection: bool,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let t = self.context_tab(&c.b).ok_or("当前没有可使用的页面")?;
        if c.b.private(t.id) {
            return Err("无痕页内可用地址栏，桌面搜索需选择普通身份".into());
        }
        if with_selection && !t.internal() && self.finder.capture.is_none() {
            let target = t.target();
            let ticket = c.page(
                self.id,
                target,
                zhi_engine::PageAction::Capture,
                Purpose::SearchSelection,
                0,
            )?;
            self.finder.capture = Some(ticket);
            self.say("正在读取此页的主动选区");
            return Ok(());
        }
        self.start_search(
            c,
            Seed {
                target: t.target(),
                initial: String::new(),
                origin: None,
            },
            w,
            cx,
        )
    }
    pub fn desktop_external(
        &mut self,
        c: &mut Core,
        origin: Origin,
        text: Option<String>,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let t = self
            .context_tab(&c.b)
            .filter(|t| !c.b.private(t.id))
            .ok_or("桌面入口不能从无痕页获取普通身份")?;
        self.start_search(
            c,
            Seed {
                target: t.target(),
                initial: text.unwrap_or_default(),
                origin: Some(origin),
            },
            w,
            cx,
        )
    }
    pub fn start_search(
        &mut self,
        c: &mut Core,
        seed: Seed,
        _w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        if !self.permits_target(c, seed.target) || c.b.private(seed.target.tab) {
            return Err("原页面已移动或为临时身份".into());
        }
        let owner = self.id;
        let ws = seed.target.workspace;
        if let Some((&id, _)) = c.hosts.forms.iter().find(|&(&id, form)| {
            matches!(form, WindowForm::Search) && c.hosts.landing.get(&id) == Some(&owner)
        }) {
            c.notify(id, Notice::ResearchKey(seed));
            return Ok(());
        }
        let id = c.reserve_window(WindowForm::Search, owner);
        c.hosts.search.insert(id, seed);
        let shared = self.shared.clone();
        cx.defer(move |cx| crate::shell::open(shared, id, ws, false, cx));
        Ok(())
    }
    pub fn mount_search(&mut self, seed: Seed, w: &mut Window, cx: &mut Cx) {
        self.finder.window = true;
        let shared = self.shared.clone();
        let c = shared.borrow();
        if self.finder.target.is_some()
            && (!self.text(Field::Finder, cx).is_empty() || self.finder.sending.is_some())
        {
            self.say("保留已有搜索草稿，未覆盖");
        } else {
            self.ws = seed.target.workspace;
            self.finder.clear();
            self.finder.origin = seed.origin;
            let value = seed
                .initial
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(1024)
                .collect::<String>();
            self.set(Field::Finder, value.clone(), w, cx);
            self.finder.change(&c, Field::Finder, seed.target, value);
        }
        if !cfg!(feature = "qa")
            && w.is_visible()
            && seed.origin.is_none_or(|o| Origin::current() == Some(o))
        {
            w.activate_window()
        }
        self.focus_field(Field::Finder, false, w, cx);
    }
    pub fn close_search(
        &mut self,
        c: &mut Core,
        restore: bool,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        crate::spaces::windows::save_placement(c, self.id, w);
        if restore && let Some(origin) = self.finder.origin.take() {
            origin.restore(hwnd(w))
        }
        self.finder.clear();
        self.retire_surface(w, cx);
        Ok(())
    }
    pub fn give_search(&mut self, c: &mut Core, parts: Submission, _w: &mut Window) -> Fallible {
        if self.finder.sending.is_some() {
            return Err("已提交给原窗口，等待回应".into());
        }
        let source = parts.source;
        c.b.resolve(source)?;
        let owner = c
            .hosts
            .landing
            .get(&self.id)
            .copied()
            .filter(|v| c.boxes.contains_key(v))
            .ok_or("原窗口已经关闭")?;
        if matches!(parts.key, Key::Local) {
            return Err("已在本机查找。可选择下方的搜索引擎或 AI 草稿。".into());
        }
        let request = c.ticket();
        let row = if let Key::Record(id, version) = parts.key {
            Some(
                self.finder
                    .records
                    .iter()
                    .find(|v| v.id == id && v.version == version && v.scope == scope(source))
                    .ok_or("原资料有变化")?
                    .clone(),
            )
        } else {
            None
        };
        let handoff = Handoff {
            catalog: parts.catalog,
            target: source,
            key: parts.key,
            query: parts.query,
            way: parts.way,
            origin: self.finder.origin,
            request,
            from: self.id,
            row,
            shift: self.mods.shift,
        };
        self.finder.sending = Some(request);
        self.finder.sent = Some(Instant::now());
        c.notify(owner, Notice::SearchSubmit(Box::new(handoff)));
        Ok(())
    }
    pub fn accept_search(&mut self, job: Handoff, w: &mut Window, cx: &mut Cx) {
        let shared = self.shared.clone();
        let mut c = shared.borrow_mut();
        let owner = job.from;
        let token = job.request;
        let result = (|| -> Fallible {
            if !c.boxes.contains_key(&owner) || c.hosts.landing.get(&owner) != Some(&self.id) {
                return Err("搜索窗口已关闭".into());
            }
            if !cfg!(feature = "qa")
                && Origin::current().is_none_or(|v| Some(&v.hwnd) != c.hosts.handles.get(&owner))
            {
                return Err("焦点已离开搜索窗口，未打开新页面".into());
            }
            if self.stack.last().is_some_and(|v| v.what.modal()) || self.parking.is_some() {
                return Err("请先处理原窗口中的确认或保存".into());
            }
            if !self.permits_target(&c, job.target)
                || self.context_tab(&c.b).map(Tab::target) != Some(job.target)
            {
                return Err("原页面已经变化，搜索草稿已保留".into());
            }
            let r = self.anchor(&Intent::Tool(Tool::Command));
            let mut prior = std::mem::take(&mut self.finder);
            if let Some(record) = job.row {
                self.finder.records.push(record)
            }
            let new_window = matches!(job.key, Key::Url | Key::Web(_) | Key::Record(..))
                && job.way == Way::Little;
            let first_free = c.next_window;
            self.mods = g::Modifiers {
                shift: job.shift,
                ..Default::default()
            };
            let input = Submission {
                catalog: job.catalog,
                source: job.target,
                field: Field::Finder,
                key: job.key,
                way: job.way,
                query: job.query,
            };
            let result = self.apply_item(&mut c, input, r, w, cx);
            self.mods = g::Modifiers::default();
            std::mem::swap(&mut self.finder, &mut prior);
            result?;
            let child = (first_free..c.next_window)
                .find(|id| matches!(c.hosts.form(*id), WindowForm::Little(_)));
            if let Some(win) = child
                && let Some(origin) = job.origin
            {
                c.hosts.return_to.insert(win, origin);
            }
            if (!new_window || child.is_none()) && !cfg!(feature = "qa") {
                w.activate_window()
            }
            Ok(())
        })();
        c.notify(owner, Notice::SearchApplied(token, result))
    }
    pub fn search_applied(
        &mut self,
        token: Id,
        result: Fallible,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        if self.finder.sending != Some(token) {
            return Ok(());
        }
        self.finder.sending = None;
        self.finder.sent = None;
        if let Err(error) = result {
            self.finder.error = error;
            return Ok(());
        }
        let shared = self.shared.clone();
        self.close_search(&mut shared.borrow_mut(), false, w, cx)
    }
    pub fn search_window_frame(&mut self, c: &Core, w: &mut Window, _cx: &mut Cx) -> Vec<Plane> {
        let vp = w.viewport_size();
        let (look, layout, _) = self.appearance(c, w);
        let p = Palette::from_look(&look);
        self.grid = Grid::new(
            f32::from(vp.width),
            f32::from(vp.height),
            look.density,
            look.style,
            &layout,
            None,
            true,
            false,
        );
        let frame = self.draw_finder(c, p, self.grid.screen, false, true);
        self.hits = frame.hits.clone();
        #[cfg(feature = "qa")]
        if c.b.current(self.ws).is_some() {
            self.trace(c, w, &[], None, self.focused(w, _cx), _cx);
        }
        vec![frame]
    }
}
