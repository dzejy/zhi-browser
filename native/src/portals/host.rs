use super::*;

struct Independent {
    owner: Entity<Shell>,
    id: Id,
    revision: u64,
}
impl Independent {
    fn new(owner: Entity<Shell>, id: Id, w: &mut Window, cx: &mut g::Context<Self>) -> Self {
        let weak = owner.downgrade();
        let handle = w.window_handle();
        w.on_window_should_close(cx, move |w, cx| {
            weak.update(cx, |s, cx| {
                s.in_surface(w, cx, |s, w, cx| s.can_join(w, cx))
            })
            .unwrap_or(true)
        });
        cx.observe_window_activation(w, |v, w, cx| {
            if !w.is_window_active() {
                v.owner.update(cx, |ui, cx| {
                    ui.in_surface(w, cx, |ui, w, cx| {
                        ui.pressed = None;
                        ui.transfer_close(w, cx);
                        ui.clear_secrets(w, cx)
                    })
                })
            }
        })
        .detach();
        cx.on_release(|v, cx| {
            let owner = v.owner.downgrade();
            let id = v.id;
            cx.defer(move |cx| {
                let _ = owner.update(cx, |s, cx| s.joined(id, cx));
            })
        })
        .detach();
        cx.spawn_in(w, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(42))
                    .await;
                if handle
                    .update(cx, |_, w, cx| {
                        this.update(cx, |view, cx| {
                            let old = view.revision;
                            let (revision, changed) = view.owner.update(cx, |ui, cx| {
                                ui.in_surface(w, cx, |ui, w, cx| ui.panel_tick(view.id, w, cx))
                            });
                            if revision != old || changed {
                                view.revision = revision;
                                cx.notify()
                            }
                        })
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        cx.observe(&owner, |v, _, cx| {
            // Prompt pointer/keyboard repaint. Do not forward an unrelated
            // wallpaper animation or inactive main-window frame.
            if v.owner
                .read(cx)
                .portal
                .child
                .as_ref()
                .is_some_and(|p| p.state.as_ref().is_some_and(|s| s.ui_dirty))
            {
                cx.notify()
            }
        })
        .detach();
        Self {
            owner,
            id,
            revision: 0,
        }
    }
}
impl Render for Independent {
    fn render(&mut self, w: &mut Window, cx: &mut g::Context<Self>) -> impl IntoElement {
        self.owner.update(cx, |ui, cx| {
            ui.in_surface(w, cx, |s, w, cx| {
                if s.portal.active && s.portal.id() == Some(self.id) {
                    s.ui_dirty = false;
                    s.render_current(w, cx).into_any_element()
                } else {
                    g::div().into_any_element()
                }
            })
        })
    }
}

fn bring_if_current(owner: isize, w: &mut Window) {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    if cfg!(feature = "qa") || owner == 0 {
        return;
    }
    // SAFETY: never change focus after the user switches applications.
    if unsafe { GetForegroundWindow() } as isize == owner {
        w.activate_window()
    }
}
impl Shell {
    pub(super) fn detach_tool(&mut self, c: &mut Core, w: &mut Window, cx: &mut Cx) -> Fallible {
        if self.portal.active || self.portal.occupied() {
            return Err("已有独立工具窗口，请先合回".into());
        }
        if !self.surfaces.form.main() || self.surfaces.lens.is_some() {
            return Err("请先结束临时查阅，再将工具移到独立窗口".into());
        }
        let layer = self
            .pop()
            .filter(|l| detachable(&l.what))
            .ok_or("此工具不支持独立使用")?;
        let tool = layer.what.tool().unwrap();
        let target = layer.target;
        if !self.permits_target(c, target) {
            return Err("来源已关闭或移动，原稿保留在此".into());
        }
        if c.b.private(target.tab) {
            return Err("临时身份面板留在原窗口".into());
        }
        let focus = self.focused(w, cx);
        if focus.is_some_and(|f| self.edits.get(&f).is_some_and(|e| e.read(cx).composing())) {
            return Err("中文输入完成后可移到独立窗口".into());
        }
        let from = layer.presentation;
        let side = self
            .stack
            .is_empty()
            .then(|| self.dock.as_ref().map(|d| d.0))
            .flatten();
        let anchor = layer.fallback;
        let id = c.reserve_window(WindowForm::Panel, self.id);
        let request = Request {
            surface: id,
            tool,
            target,
            side,
            focus,
            from,
            anchor,
        };
        self.portal.pending = Some(request);
        self.portal.owner = Some(w.window_handle());
        let owner = cx.entity();
        let for_error = cx.weak_entity();
        let shared = self.shared.clone();
        let parent = hwnd(w);
        cx.defer(move |cx| {
            let (width, height) = WindowForm::Panel.size();
            let first = g::Bounds::centered(None, size(px(width), px(height)), cx);
            let opts = g::WindowOptions {
                focus: false,
                window_bounds: Some(g::WindowBounds::Windowed(first)),
                titlebar: None,
                window_min_size: Some(size(px(374.), px(342.))),
                app_id: Some("Zhi.Browser5".to_owned()),
                ..Default::default()
            };
            let opened = cx.open_window(opts, move |w, cx| {
                w.set_window_title(&format!("智浏览器 · {}", tool.label()));
                let mounted = owner.update(cx, |s, cx| s.mount_panel(request, w, cx));
                let window = cx.new(|cx| Independent::new(owner, id, w, cx));
                if mounted {
                    bring_if_current(parent, w)
                } else {
                    w.defer(cx, |w, _| w.remove_window())
                }
                window
            });
            cx.spawn(async move |cx| {
                if opened.await.is_err() {
                    cx.update(|cx| {
                        let _ = for_error.update(cx, |ui, cx| {
                            if ui.portal.pending.is_some_and(|p| p.surface == id) {
                                ui.portal.pending = None;
                                ui.say("无法创建工具窗口，已保留原面板");
                                cx.notify()
                            }
                        });
                        shared.borrow_mut().drop_tool_host(id)
                    });
                }
            })
            .detach()
        });
        Ok(())
    }
    fn mount_panel(&mut self, launch: Request, w: &mut Window, cx: &mut Cx) -> bool {
        if self
            .portal
            .pending
            .is_none_or(|v| v.surface != launch.surface)
        {
            return false;
        }
        self.portal.pending = None;
        let shared = self.shared.clone();
        let mut c = shared.borrow_mut();
        let id = launch.surface;
        if self
            .pop()
            .is_none_or(|l| !matching(launch, l) || l.presentation != launch.from)
            || !self.permits_target(&c, launch.target)
            || self.surfaces.closing
            || self.portal.child.is_some()
        {
            c.drop_tool_host(id);
            self.say("原面板已经变化，已取消移窗");
            cx.notify();
            return false;
        }
        windows::init_window(&mut c, id, w);
        #[cfg(feature = "qa")]
        {
            use windows_sys::Win32::UI::WindowsAndMessaging::*;
            // SAFETY: test host only, below active desktop windows.
            unsafe {
                SetWindowPos(
                    hwnd(w) as _,
                    HWND_BOTTOM,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
        let mut layer = if launch.side.is_some() {
            self.dock.take().unwrap().1
        } else {
            self.stack.pop().unwrap()
        };
        self.stack.clear();
        self.using_dock = false;
        self.pending_focus = None;
        self.keyboard = None;
        layer.presentation = Presentation::Child;
        layer.parent_row = false;
        let family = group(launch.tool).unwrap();
        let mut edits = EditMap::new();
        for f in self
            .edits
            .keys()
            .copied()
            .filter(|&f| moves(family, f))
            .collect::<Vec<_>>()
        {
            if let Some(e) = self.edits.remove(&f) {
                edits.insert(f, e);
            }
        }
        let mut query = Query {
            token: (id + 1) << 40,
            ..Default::default()
        };
        query.switch(&mut self.draft);
        let focus = cx.focus_handle();
        focus.focus(w, cx);
        let state = Box::new(Local {
            pictures: (family == Group::Notes).then(crate::screen::Studio::default),
            grid: self.grid.clone(),
            hits: Vec::new(),
            keyboard: None,
            hover: None,
            mouse: (-4., -4.),
            pressed: None,
            stack: vec![layer.clone()],
            dock: None,
            using_dock: false,
            ws: launch.target.workspace,
            focus,
            web_focus: false,
            pending_focus: launch.focus.filter(|f| edits.contains_key(f)),
            to_page: None,
            edits,
            query,
            notice: None,
            mods: g::Modifiers::default(),
            hovered: Instant::now(),
            ui_dirty: true,
            surfaces: crate::spaces::Surfaces::new(&c, id),
        });
        self.portal.child = Some(Child {
            launch,
            handle: w.window_handle(),
            state: Some(state),
            queue: VecDeque::new(),
            bring: false,
            joining: false,
            top: false,
            root: layer,
            show: None,
            quick: None,
            hidden: false,
            focused: None,
            picture: None,
            address: None,
        });
        c.repaint();
        cx.notify();
        true
    }
    fn can_join(&mut self, w: &mut Window, cx: &mut Cx) -> bool {
        let Some(child) = self.portal.child.as_ref() else {
            return true;
        };
        if child.joining {
            return true;
        }
        if !self.portal.active {
            return false;
        }
        if self
            .focused(w, cx)
            .and_then(|f| self.edits.get(&f))
            .is_some_and(|e| e.read(cx).composing())
        {
            self.say("输入法选词完成后即可合回");
            self.ui_dirty = true;
            cx.notify();
            return false;
        }
        if group(child.launch.tool) == Some(Group::Notes) {
            if self.studio.writing() {
                self.say("附件正在保存，完成后可以合回");
                return false;
            }
            if self.studio_open() {
                self.studio_back(w, cx)
            }
            self.studio.drop_shot(w, cx)
        }
        let focused = self.focused(w, cx);
        let child = self.portal.child.as_mut().unwrap();
        child.joining = true;
        child.focused = focused;
        if let Ok(mut c) = self.shared.try_borrow_mut() {
            windows::save_placement(&mut c, child.launch.surface, w)
        }
        true
    }
    pub(crate) fn merge_tool(&mut self, w: &mut Window, cx: &mut Cx, hide: bool) {
        if self.can_join(w, cx) {
            if let Some(child) = &mut self.portal.child {
                child.hidden = hide
            }
            w.remove_window()
        }
    }
    fn joined(&mut self, id: Id, cx: &mut Cx) {
        if self
            .portal
            .child
            .as_ref()
            .is_none_or(|p| p.launch.surface != id)
        {
            return;
        }
        let mut child = self.portal.child.take().unwrap();
        let Some(mut state) = child.state.take() else {
            return;
        };
        let shared = self.shared.clone();
        let mut c = shared.borrow_mut();
        c.drop_tool_host(id);
        let family = group(child.launch.tool).unwrap();
        if let Some(queue) = c.boxes.get_mut(&self.id) {
            while let Some(n) = child.queue.pop_back() {
                queue.push_front(n)
            }
        }
        let can_show = !child.hidden
            && self.stack.is_empty()
            && self.dock.is_none()
            && self.surfaces.lens.is_none()
            && self.ws == child.launch.target.workspace
            && self
                .context_tab(&c.b)
                .is_some_and(|t| t.target() == child.launch.target);
        let side = child.launch.side;
        let mut layers = mem::take(&mut state.stack);
        if layers.is_empty() {
            layers.push(child.root)
        }
        let root = &mut layers[0];
        root.presentation = child.launch.from;
        root.fallback = child.launch.anchor;
        root.parent_row = false;
        let focus = child.focused;
        for (field, editor) in state.edits {
            if field.secret() {
                continue;
            }
            if can_show
                || moves(family, field) && field != Field::Query
                || !self.edits.contains_key(&field)
            {
                self.edits.insert(field, editor);
            }
        }
        if can_show {
            state.query.switch(&mut self.draft);
            if let Some(side) = side {
                self.dock = Some((side, layers.remove(0)));
                self.using_dock = layers.is_empty()
            }
            self.stack = layers;
            self.pending_focus = focus.filter(|f| self.edits.contains_key(f));
        } else {
            let key = (child.launch.tool, scope(child.launch.target));
            self.portal.query_memory.insert(key, state.query.text);
            self.portal.cached.insert(key, root.scroll);
            if !child.hidden {
                self.say("已收回工具，当前页面未改变。回到原工作区可继续")
            }
        }
        c.repaint();
        self.ui_dirty = true;
        cx.notify();
    }
    fn panel_tick(&mut self, id: Id, w: &mut Window, cx: &mut Cx) -> (u64, bool) {
        if !self.portal.active || self.portal.id() != Some(id) {
            return (0, false);
        }
        let shared = self.shared.clone();
        let (changes, request, queue, bring, show, quick, photo, address) = {
            let child = self.portal.child.as_mut().unwrap();
            if child.joining {
                return (0, false);
            }
            let mut c = shared.borrow_mut();
            let mut queue = c.boxes.get_mut(&id).map(mem::take).unwrap_or_default();
            // Broadcast and grant changes are consumed once on the main host.
            queue.retain(|n| matches!(n, Notice::Message(_)));
            queue.append(&mut child.queue);
            (
                c.version,
                child.launch,
                queue,
                mem::take(&mut child.bring),
                child.show.take(),
                child.quick.take(),
                child.picture.take(),
                child.address.take(),
            )
        };
        let changed = bring || !queue.is_empty();
        if bring {
            let owner = shared
                .borrow()
                .hosts
                .handles
                .get(&self.id)
                .copied()
                .unwrap_or_default();
            bring_if_current(owner, w)
        }
        for note in queue {
            if let Err(error) = self.on_notice(note, w, cx) {
                self.say(error)
            }
        }
        if group(request.tool) == Some(Group::Notes) {
            self.screen_idle(w, cx)
        }
        if group(request.tool) == Some(Group::Transfer) {
            self.transfer_maintain(&shared.borrow(), w, cx)
        }
        if let Some(field) = self.pending_focus.take() {
            self.focus_field(field, false, w, cx)
        }
        if self
            .notice
            .as_ref()
            .is_some_and(|(_, time)| time.elapsed().as_millis() > 3500)
        {
            self.notice = None;
            self.ui_dirty = true
        }
        if show.is_some() || quick.is_some() || photo.is_some() || address.is_some() {
            let mut c = shared.borrow_mut();
            let outcome = (|| -> Fallible {
                if !self.permits_target(&c, request.target) {
                    return Err("来源页面已变化，保留独立窗口的原稿".into());
                }
                if self.stack.len() > 1 || self.pop().is_some_and(|l| l.what.modal()) {
                    return Err("请先处理独立窗口中的确认或子页面".into());
                }
                if let Some(next) = show {
                    self.show(
                        &mut c,
                        Sheet::Tool(next),
                        Intent::Tool(next),
                        self.fallback(),
                        2,
                        w,
                        cx,
                    )?;
                }
                if let Some(action) = quick {
                    self.lab_action(&mut c, action, w, cx)?
                }
                if let Some((target, png)) = photo {
                    self.lab_screen_png(&mut c, target, png, w, cx)?
                }
                if let Some(query) = address {
                    self.lab_append_question(&mut c, request.target, query, w, cx)?
                }
                Ok(())
            })();
            if let Err(message) = outcome {
                self.say(message)
            }
        }
        self.passage_idle(w, cx);
        self.query_idle(w, cx);
        self.to_page = None;
        (changes, changed || self.ui_dirty)
    }
    pub fn panel_frame(&mut self, c: &Core, w: &mut Window, cx: &mut Cx) -> Vec<Plane> {
        let size = w.viewport_size();
        let p = c.colors(self.ws, w);
        self.grid = Grid::new(
            f32::from(size.width),
            f32::from(size.height),
            c.b.prefs.density,
            c.b.prefs.style,
            c.b.prefs.layout(),
            None,
            true,
            false,
        );
        let b = self.grid.screen;
        let mut view = Plane::new(2, &self.hover, &self.pressed, &self.keyboard);
        let Some(mut layer) = self.stack.pop() else {
            return vec![];
        };
        let child = self.portal.child.as_ref().unwrap();
        let h = b.top(37.);
        let id = child.launch.surface;
        view.art.box_(h, 0., p.base);
        view.hit(h, Intent::Move, "拖动独立窗口");
        let tools = h.tail(187.);
        let name = c.b.identity_label(child.launch.target.environment);
        view.art.left(
            h.skip(13.).trim(192.),
            format!("{}   ·   {name}", child.launch.tool.label()),
            13.,
            630.,
            p.text,
        );
        view.key(
            p,
            tools.left(61.).pad(3.),
            entry(Op::Top),
            "置顶",
            child.top,
        );
        view.key(
            p,
            tools.skip(61.).left(75.).pad(3.),
            entry(Op::Merge),
            "合回",
            false,
        );
        view.key(p, tools.tail(51.).pad(3.), entry(Op::Hide), "×", false);
        if layer.what == Sheet::Studio {
            self.grid.screen = b.below(h.h);
            let preview = self.draw_studio(c, p, &mut layer);
            self.grid.screen = b;
            self.stack.push(layer);
            self.hits = view.hits.iter().chain(&preview.hits).cloned().collect();
            #[cfg(feature = "qa")]
            if c.b.current(self.ws).is_some() {
                self.trace(c, w, &[], Some(b), self.focused(w, cx), cx)
            }
            return vec![view, preview];
        }
        let mut panel = if c.b.space(self.ws).is_none() {
            let mut m = Panel::named("来源已关闭");
            m.explain("已保留输入。请合回原窗口后查看草稿。", Tone::Warn);
            m
        } else {
            self.contents(c, &layer, cx)
        };
        self.panel_headers(c, &layer, &mut panel);
        panel.feedback = self.notice.as_ref().map(|n| n.0.clone());
        let focused = self.focused(w, cx);
        panel.paint(
            &mut view,
            &mut layer,
            p,
            b,
            h,
            Some(b.below(h.h)),
            focused,
            &c.b.prefs,
            w,
        );
        self.stack.push(layer);
        self.hits = view.hits.clone();
        #[cfg(feature = "qa")]
        if c.b.current(self.ws).is_some() {
            self.trace(c, w, &[], Some(b), focused, cx)
        }
        let _ = id;
        vec![view]
    }
}
impl Core {
    fn drop_tool_host(&mut self, id: Id) {
        if matches!(self.hosts.forms.get(&id), Some(WindowForm::Panel)) {
            self.hosts.detach(id);
            self.boxes.remove(&id);
            self.repaint()
        }
    }
}
fn scope(t: Target) -> Scope {
    Scope {
        workspace: t.workspace,
        environment: t.environment,
    }
}
