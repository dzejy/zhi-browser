use crate::{
    geometry::Rect,
    model::*,
    navigation::{self, HOME},
    prefs::{ICONS, SPACE_COLORS, Side, Tool},
    runtime::{Core, Notice, Purpose, record},
    shell::{Cx, Shell},
    storage::Update,
    ui::*,
};
use gpui::{self as g, Window};
use std::{collections::HashSet, time::Instant};
use zhi_data::{Kind, Scope};
use zhi_engine::{Action, Command, PageAction};

impl Shell {
    pub fn run(&mut self, id: Intent, r: Rect, depth: u8, w: &mut Window, cx: &mut Cx) {
        if id == Intent::None || self.shared.borrow().parking_window(self.id) {
            return;
        }
        self.last_action = Instant::now();
        self.using_dock = depth == 1 && self.dock.is_some();
        self.notice = None;
        if matches!(id, Intent::Dismiss | Intent::Back) {
            self.dismiss(false, w, cx);
            return;
        }
        let shared = self.shared.clone();
        if depth == 0 && !self.stack.is_empty() && id.primary() {
            self.transfer_close(w, cx);
            self.clear_secrets(w, cx);
        }
        let result = {
            let mut c = shared.borrow_mut();
            let started = Instant::now();
            let count = c.b.prefs.local_stats
                && !matches!(
                    id,
                    Intent::Flip(Flag::Stats) | Intent::Accept(Confirm::ResetStats)
                );
            let handoff = if depth == 0
                && matches!(
                    id,
                    Intent::Choose(_)
                        | Intent::SpaceOp(crate::spaces::Op::Group(crate::spaces::GroupOp::Jump(
                            _
                        )))
                )
                && !self.portal.active
                && self.surfaces.form.main()
                && self.stack.is_empty()
                && self.surfaces.lens.is_none()
                && self.surfaces.drag.is_none()
                && self.dock.is_none()
                && !self.finder.visible()
                && !self.grid.overlay_title
                && !self.chrome.web_full
                && !self.chrome.full
                && self.surfaces.positions.len() == 1
            {
                c.b.space(self.ws)
                    .filter(|s| s.split.is_empty() && s.window == self.id)
                    .map(|s| (s.id, s.active))
            } else {
                None
            };
            let mut result = self.execute(&mut c, id, r, depth, w, cx);
            if let Some((ws, from)) = handoff
                && result.is_ok()
                && self.ws == ws
                && self.stack.is_empty()
                && self.notice.is_none()
                && let Some(to) = self.to_page
                && to != from
                && c.b.current(ws).is_some_and(|t| t.id == to)
                && self.surfaces.positions.get(&from) == Some(&self.grid.page)
            {
                let vp = w.viewport_size();
                if self.grid.screen.w == f32::from(vp.width)
                    && self.grid.screen.h == f32::from(vp.height)
                {
                    let viewport = self
                        .grid
                        .page
                        .viewport(crate::shell::hwnd(w), w.scale_factor());
                    match c.swap_visible(self.id, from, to, viewport) {
                        Ok(true) => {
                            self.surfaces.positions.remove(&from);
                            self.surfaces.positions.insert(to, self.grid.page);
                            // Align the native sibling handoff with the next app frame.
                            // Schedule WM_PAINT after input returns, without synchronous
                            // recursion or invalidation of any child or desktop window.
                            let owned = crate::shell::hwnd(w) as *mut std::ffi::c_void;
                            if !owned.is_null() {
                                w.refresh();
                                unsafe {
                                    windows_sys::Win32::Graphics::Gdi::InvalidateRect(
                                        owned,
                                        std::ptr::null(),
                                        0,
                                    );
                                }
                            }
                        }
                        Ok(false) => {}
                        Err(e) => result = Err(e),
                    }
                }
            }
            if count {
                self.count_action(&mut c, self.mouse_dispatch, started, &result)
            }
            result
        };
        if let Err(e) = result {
            self.say(e)
        }
        cx.notify()
    }
    pub fn dismiss(&mut self, all: bool, w: &mut Window, cx: &mut Cx) {
        if self.studio_open() {
            self.studio_back(w, cx);
            return;
        }
        if let Some(layer) = self.stack.pop_if(|l| l.internal) {
            let shared = self.shared.clone();
            let c = shared.borrow();
            self.save_panel_view(&layer, cx);
            self.pause_page(&layer, &c);
            self.transfer_close(w, cx);
            self.clear_secrets(w, cx);
            self.for_shell(w, cx);
            cx.notify();
            return;
        }
        if self
            .stack
            .last()
            .is_some_and(|l| l.presentation == crate::portals::Presentation::Page)
        {
            self.transfer_close(w, cx);
            self.clear_secrets(w, cx);
            if let Err(error) = self.leave_page() {
                self.say(error)
            }
            cx.notify();
            return;
        }
        if self.map_only() {
            self.leave_map();
            cx.notify();
            return;
        }
        if !all {
            let shared = self.shared.clone();
            let mut c = shared.borrow_mut();
            if self.network_back(w, cx) {
                cx.notify();
                return;
            }
            match self.pop().and_then(|l| l.what.tool()) {
                Some(Tool::Ai | Tool::Rules | Tool::Tasks | Tool::Translate)
                    if self.lab_back(&mut c, w, cx) =>
                {
                    cx.notify();
                    return;
                }
                Some(Tool::Downloads | Tool::Sniff | Tool::Import)
                    if self.transfer_back(&mut c, w, cx) =>
                {
                    cx.notify();
                    return;
                }
                _ => {}
            }
        }
        if self.portal.active && self.stack.len() <= 1 {
            self.merge_tool(w, cx, false);
            return;
        }
        let old = if self.stack.is_empty() && self.using_dock {
            self.dock.take().map(|(_, l)| l)
        } else {
            self.stack.pop()
        };
        if all {
            self.transfer_close(w, cx);
            self.stack.clear()
        }
        self.keyboard = None;
        self.using_dock = false;
        if let Some(layer) = old {
            self.save_panel_view(&layer, cx);
            self.clear_secrets(w, cx);
            if layer.what == Sheet::Tool(Tool::Command) {
                self.finder.clear()
            }
            if layer.what == Sheet::DragImage {
                self.surfaces.staged = None
            }
            if layer.what == Sheet::Tool(Tool::Find) {
                let _ = self.shared.borrow().act(layer.target.tab, Action::StopFind);
            }
            if let Sheet::Permission(tab, request) = layer.what {
                let _ = self.shared.borrow().host.send(Command::Permission {
                    tab,
                    doc: layer.target.document,
                    request,
                    allow: false,
                });
            }
            self.for_shell(w, cx);
            if let Some(field) = layer.source.filter(|f| {
                !self.stack.is_empty() || matches!(f, Field::Home | Field::Search | Field::Address)
            }) {
                self.pending_focus = Some(field)
            } else if self.stack.is_empty() {
                self.to_page = Some(layer.target.tab);
                if layer.keyboard {
                    self.keyboard = self
                        .hits
                        .iter()
                        .find(|h| {
                            h.action == layer.anchor
                                && layer.origin.map_or(h.r == layer.fallback, |s| h.spot == s)
                        })
                        .map(Hit::mark);
                    if self.keyboard.is_some() {
                        self.to_page = None
                    }
                }
            }
        }
        cx.notify()
    }
    pub fn search_rows(&mut self, c: &Core, l: &Layer) -> Fallible {
        let kind = match l.what {
            Sheet::Tool(Tool::History) => Some(Kind::History),
            Sheet::Tool(Tool::Bookmarks) => Some(Kind::Bookmark),
            Sheet::Tool(
                Tool::Note | Tool::Library | Tool::Ai | Tool::Tasks | Tool::Rules | Tool::Translate,
            ) => None,
            _ => return Ok(()),
        };
        let scope = Scope {
            workspace: l.target.workspace,
            environment: l.target.environment,
        };
        self.draft.token += 1;
        self.draft.loading = false;
        if c.b.scope_private(scope) {
            self.draft.rows.clear();
            return Ok(());
        }
        c.store.query(
            self.id,
            self.draft.token,
            scope,
            kind,
            self.draft.query.clone(),
        )?;
        self.draft.loading = true;
        Ok(())
    }
    pub fn show(
        &mut self,
        c: &mut Core,
        what: Sheet,
        anchor: Intent,
        r: Rect,
        d: u8,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        if self.map_only() {
            self.surfaces.quiet = self.hover.as_ref().map(|v| v.action.clone());
            self.surfaces.map = None;
        }
        let origin = self
            .hits
            .iter()
            .find(|h| h.depth == d && h.r == r && h.action == anchor)
            .map(|h| h.spot);
        if d == 0
            && self.stack.last().is_some_and(|l| {
                l.what == what
                    && l.anchor == anchor
                    && l.origin == origin
                    && (origin.is_some() || l.fallback == r)
            })
        {
            self.stack.clear();
            self.for_shell(w, cx);
            return Ok(());
        }
        if self
            .dock
            .as_ref()
            .is_some_and(|(_, dock)| dock.what == what)
            && what.tool().is_some()
        {
            self.stack.clear();
            self.using_dock = true;
            let panel = self.contents(c, &self.dock.as_ref().unwrap().1, cx);
            if let Some(f) = panel.first {
                self.focus_field(f, false, w, cx)
            }
            if let Some((side, layer)) = &self.dock {
                let at = if layer.presentation == crate::portals::Presentation::Held {
                    "原位置"
                } else if *side == Side::Left {
                    "左侧"
                } else {
                    "右侧"
                };
                self.say(format!("已定位到{at}的{}", layer.what.name()))
            }
            return Ok(());
        }
        let t = self.context_tab(&c.b).ok_or("请先选择工作区")?.clone();
        let target = match &what {
            Sheet::Tab(id) => c.b.tab(*id).ok_or("标签已关闭")?.target(),
            Sheet::Collections(crate::spaces::TabSection::Properties(id)) => {
                c.b.tab(*id).ok_or("标签已关闭")?.target()
            }
            _ if d > 0 && !(d == 1 && self.surfaces.target().is_some()) => {
                self.visible_layer().map(|l| l.target).unwrap_or(t.target())
            }
            _ => t.target(),
        };
        if let Some(tool) = what.tool() {
            if matches!(
                tool,
                Tool::Proxy
                    | Tool::Downloads
                    | Tool::Sniff
                    | Tool::Ai
                    | Tool::Translate
                    | Tool::Tasks
                    | Tool::Agent
                    | Tool::Rules
                    | Tool::Scripts
                    | Tool::Extensions
                    | Tool::Filter
                    | Tool::Media
                    | Tool::Privacy
                    | Tool::Passwords
            ) {
                c.ensure_network(target.environment)
            }
            if self.portal.route(tool, target)? {
                self.say("已定位独立工具窗口");
                return Ok(());
            }
            if self.portal.active && !self.portal.accepts(tool) {
                return Err("请在主窗口使用此工具。当前输入和任务会保留".into());
            }
        }
        if d == 0
            && let Some(v) = self.stack.last().cloned()
        {
            self.save_panel_view(&v, cx)
        }
        let focus = self.focused(w, cx);
        let mut layer = Layer::new(what.clone(), anchor, r, target, focus);
        if crate::directory::applies(&what) {
            layer.stamp = crate::directory::stamp(&c.b.prefs);
            if d > 0
                && self
                    .stack
                    .last()
                    .is_some_and(|p| crate::directory::applies(&p.what) && p.stamp != layer.stamp)
            {
                return Err("另一窗口更新了首页，请返回最新列表".into());
            }
        }
        layer.origin = origin;
        layer.parent_row = d >= 1;
        layer.keyboard = self.keyboard.is_some();
        if d == 0 {
            self.stack.clear()
        }
        if self.stack.len() >= 7 {
            self.stack.truncate(6)
        }
        self.for_shell(w, cx);
        self.keyboard = None;
        self.pending_focus = None;
        let mut focus = None;
        match what {
            Sheet::Tool(Tool::Settings) | Sheet::Center(_) => {
                focus = self.center_open(c, &mut layer, w, cx)
            }
            Sheet::Engine | Sheet::Catalog(_) => focus = self.catalog_open(c, &mut layer, w, cx)?,
            Sheet::Notes(crate::notebook::View::Edit(f)) => focus = Some(f),
            Sheet::Tool(Tool::Theme | Tool::Layout) | Sheet::MenuItem(_) | Sheet::Decor(_) => {
                focus = self.design_open(c, self.ws, &layer, w, cx)?
            }
            Sheet::Record(_) | Sheet::Study(_) => focus = self.local_open(c, &layer, w, cx)?,
            Sheet::Create => {
                let n = c.b.workspaces.len();
                self.draft.icon = n % ICONS.len();
                self.draft.color = n % SPACE_COLORS.len();
                self.draft.identity = Some(NewIdentity::Independent);
                self.set(Field::Name, "", w, cx);
                self.set(Field::Line, "", w, cx);
                focus = Some(Field::Name);
            }
            Sheet::Space(id) => {
                let ws = c.b.space(id).ok_or("工作区已移除")?;
                self.draft.icon = ICONS.iter().position(|s| *s == ws.icon).unwrap_or(0);
                self.draft.color = SPACE_COLORS
                    .iter()
                    .position(|&s| s == ws.color)
                    .unwrap_or(0);
                self.set(Field::Name, &ws.name, w, cx)
            }
            Sheet::Collections(crate::spaces::TabSection::Folder(branch))
                if !branch.path.is_empty() =>
            {
                self.set(Field::Folder, branch.path.clone(), w, cx);
                self.set(Field::Tag, branch.glyph(&c.b), w, cx);
            }
            Sheet::Collections(crate::spaces::TabSection::Properties(id)) => {
                let item = c.b.tab(id).ok_or("标签已关闭")?;
                self.set(Field::Folder, item.folder.clone(), w, cx);
                self.set(Field::Tag, item.glyph.clone(), w, cx);
                self.set(Field::Title, item.label.clone(), w, cx);
                focus = Some(Field::Title);
            }
            Sheet::Collections(crate::spaces::TabSection::Review(
                crate::spaces::tabs::Batch::Folder,
                _,
            )) => focus = Some(Field::Folder),
            Sheet::Interactions => self.set(Field::Tag, "", w, cx),
            Sheet::Keyboard => {
                self.set(Field::KeyQuery, "", w, cx);
                focus = Some(Field::KeyQuery)
            }
            Sheet::KeyEdit(i) => {
                let k =
                    c.b.prefs
                        .shortcuts
                        .value(crate::shortcuts::CATALOG.get(i).ok_or("未知组合键")?.0);
                self.set(Field::Chord, k, w, cx);
                self.surfaces.key_before = Some((i, k.to_owned()));
                focus = Some(Field::Chord)
            }
            Sheet::Tab(id) => {
                self.set(
                    Field::Title,
                    c.b.tab(id).ok_or("标签已关闭")?.display(),
                    w,
                    cx,
                );
            }
            Sheet::Link(i, j) => {
                let group = c.b.prefs.categories.get(i).ok_or("分类不存在")?;
                let link = group.links.get(j);
                self.set(Field::Title, link.map_or("", |l| l.name.as_str()), w, cx);
                self.set(Field::Url, link.map_or("", |l| l.url.as_str()), w, cx);
                self.set(
                    Field::Glyph,
                    link.and_then(|l| c.b.prefs.icons.get(&l.url))
                        .cloned()
                        .unwrap_or_default(),
                    w,
                    cx,
                );
                focus = Some(Field::Title)
            }
            Sheet::Group(i) => {
                self.set(
                    Field::Title,
                    c.b.prefs.categories.get(i).map_or("", |g| g.name.as_str()),
                    w,
                    cx,
                );
                focus = Some(Field::Title)
            }
            Sheet::Route(_) | Sheet::Tool(Tool::Proxy) => {
                self.network_open(c, &mut layer, w, cx)?
            }
            Sheet::Tool(Tool::Ai | Tool::Rules | Tool::Tasks | Tool::Translate) => {
                self.lab_open(c, &layer, w, cx)?
            }
            Sheet::Tool(Tool::Downloads | Tool::Sniff | Tool::Import) => {
                self.transfer_open(c, &layer, w, cx)?
            }
            Sheet::Tool(
                Tool::Privacy
                | Tool::Media
                | Tool::Scripts
                | Tool::Extensions
                | Tool::Filter
                | Tool::Passwords,
            ) => self.site_open(c, &layer, w, cx)?,
            Sheet::Tool(Tool::Windows | Tool::WebPanel) => {
                self.set(Field::Lookup, "", w, cx);
            }
            Sheet::Tool(Tool::Quick) => {
                self.set(Field::Flash, "", w, cx);
                focus = Some(Field::Flash);
            }
            Sheet::Tool(Tool::Find) => {
                focus = Some(Field::Find);
                self.draft.results = None;
                self.draft.query.clear()
            }
            Sheet::Tool(Tool::Star) => {
                if t.internal() || c.b.private(t.id) {
                    return Err("请在普通网页添加书签".into());
                }
                self.set(Field::Title, t.display(), w, cx);
                self.set(Field::Url, &t.url, w, cx);
                self.set(Field::Folder, "", w, cx);
                focus = Some(Field::Title)
            }
            Sheet::Tool(Tool::Command) => {
                self.begin_search(c, target, w, cx);
                focus = Some(Field::Finder);
            }
            Sheet::Tool(Tool::Agent) => {
                self.set(Field::Query, "", w, cx);
            }
            Sheet::Tool(Tool::Tabs | Tool::History | Tool::Bookmarks | Tool::Library)
            | Sheet::Spaces => {
                let restored = what
                    .tool()
                    .map_or_else(String::new, |k| self.cached_query(k, target));
                self.set(Field::Query, restored.clone(), w, cx);
                self.draft.query = restored;
                self.draft.rows.clear();
                if matches!(what, Sheet::Tool(Tool::Command) | Sheet::Spaces) {
                    focus = Some(Field::Query)
                }
            }
            Sheet::Tool(Tool::Note) => {
                if c.b.scope_private(Scope {
                    workspace: target.workspace,
                    environment: target.environment,
                }) {
                    return Err("无痕与临时页面不会写入笔记".into());
                }
                self.notebook.open(c, target)?;
                focus = Some(crate::library::memo(target));
                self.draft.query.clear();
                self.draft.rows.clear()
            }
            Sheet::Tool(Tool::Read) => {
                self.books.capture = None;
                c.page(self.id, target, PageAction::Capture, Purpose::Read, 0)?;
            }
            Sheet::Tool(Tool::Split) => {
                self.draft.marks.clear();
                if let Some(space) = c.b.space(self.ws)
                    && space.split.contains(&t.id)
                {
                    self.draft.marks.extend(space.split.iter().copied());
                }
                self.draft.marks.insert(t.id);
            }
            _ => {}
        }
        self.search_rows(c, &layer)?;
        self.present(c, layer);
        if let Some(f) = focus {
            self.focus_field(f, true, w, cx)
        }
        Ok(())
    }
    fn tool(
        &mut self,
        c: &mut Core,
        k: Tool,
        r: Rect,
        d: u8,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        use Tool::*;
        let t = self.context_tab(&c.b).ok_or("没有正在使用的标签")?.clone();
        if !c.b.private(t.id)
            && !matches!(k, Back | Forward | Reload | Home | Menu | More | Private)
        {
            let recent = &mut c.b.prefs.recent_tools;
            recent.retain(|t| *t != k);
            recent.insert(0, k);
            recent.truncate(10)
        }
        let tab = t.id;
        let cmd = match k {
            Back => Some(Action::Back),
            Forward => Some(Action::Forward),
            Print => Some(Action::Print),
            Dev => Some(Action::DevTools),
            Reload if !t.internal() => Some(if t.act.loading {
                Action::Stop
            } else if self.mods.shift {
                Action::HardReload
            } else {
                Action::Reload
            }),
            Sound => Some(if t.act.muted {
                Action::Unmute
            } else {
                Action::Mute
            }),
            _ => None,
        };
        if let Some(cmd) = cmd {
            self.stack.clear();
            self.for_shell(w, cx);
            c.act(tab, cmd)?;
            self.to_page = Some(tab);
            return Ok(());
        }
        match k {
            Home | Reload => {
                self.stack.clear();
                self.home.focus = false;
                self.home.scroll = 0.;
                let url = if k == Home {
                    c.b.prefs.start.clone().unwrap_or_else(|| HOME.into())
                } else {
                    HOME.into()
                };
                if t.act.dirty {
                    c.b.open(t.workspace, &url, Some(t.id), false, true)?;
                    c.changed()
                } else {
                    c.navigate(tab, &url)?
                }
            }
            Private => return self.execute(c, Intent::Private, r, d, w, cx),
            Dark => {
                c.site_dark(self.id, t.target(), !t.act.dark)?;
                self.stack.clear();
            }
            Clipboard => {
                cx.write_to_clipboard(g::ClipboardItem::new_string(t.url));
                self.say("已复制当前网址");
                self.stack.clear();
            }
            _ => return self.show(c, Sheet::Tool(k), Intent::Tool(k), r, d, w, cx),
        }
        c.repaint();
        Ok(())
    }
    fn submit(
        &mut self,
        c: &mut Core,
        f: Field,
        r: Rect,
        d: u8,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        if f == Field::Finder {
            return self.search_action(
                c,
                crate::search::Op::SearchHere(self.mods.shift),
                r,
                d,
                w,
                cx,
            );
        }
        if f == Field::Flash {
            let target = self
                .visible_layer()
                .filter(|l| l.what == Sheet::Tool(Tool::Quick))
                .ok_or("快查已关闭")?
                .target;
            c.b.resolve(target)?;
            if self.context_tab(&c.b).map(|t| t.target()) != Some(target) {
                return Err("原标签已经变化，请重新打开快查".into());
            }
            let url = navigation::search(c.b.engine(target.workspace).2, &self.text(f, cx))?;
            let way = if self.mods.shift {
                crate::spaces::Way::Little
            } else {
                crate::spaces::Way::Tab
            };
            self.begin_reading(c, target, &url, way, r, w, cx)?;
            self.finder.clear();
            self.set(f, "", w, cx);
            return Ok(());
        }
        if f == Field::Lens {
            return self.lens_input(c, w, cx);
        }
        if f == Field::Lookup && self.mods.shift {
            return self.surface_action(
                c,
                crate::spaces::Op::Open(crate::spaces::Way::Little),
                r,
                d,
                w,
                cx,
            );
        }
        let input = self.text(f, cx);
        if matches!(f, Field::Address | Field::Search | Field::Home) {
            if crate::search::local_request(&input) {
                self.show(
                    c,
                    Sheet::Tool(Tool::Command),
                    Intent::Tool(Tool::Command),
                    r,
                    0,
                    w,
                    cx,
                )?;
                self.set(Field::Finder, input, w, cx);
                return Ok(());
            }
            let engine = c.b.engine(self.ws).2;
            let url = if f == Field::Search {
                navigation::search(engine, &input)?
            } else {
                navigation::classify(&input, engine, &c.b.prefs.aliases)?
            };
            let t = self.context_tab(&c.b).ok_or("目标标签已关闭")?.clone();
            self.stack.clear();
            if f == Field::Address && self.addr.as_ref().is_none_or(|(id, _)| *id != t.id) {
                if let Some((source, _)) = &self.addr
                    && let Some(old) = c.b.tab(*source).filter(|v| !c.b.private(v.id))
                {
                    self.finder.rescue(old.scope(), input)
                }
                return Err("原标签已经变化，未在新标签访问这个地址".into());
            }
            if self.mods.shift && !url.starts_with("zhi:") {
                self.finder.clear();
                return self.begin_reading(
                    c,
                    t.target(),
                    &url,
                    crate::spaces::Way::Little,
                    r,
                    w,
                    cx,
                );
            }
            self.finder.clear();
            if self.mods.alt || t.act.dirty {
                c.b.open(t.workspace, &url, Some(t.id), false, true)?;
                c.changed()
            } else {
                c.navigate(t.id, &url)?
            }
            self.nav_memory.remove(&t.id);
            if f != Field::Address {
                self.set(f, "", w, cx)
            }
            self.for_shell(w, cx);
            self.addr = None;
            self.to_page = c.b.current(self.ws).map(|t| t.id);
            Ok(())
        } else {
            let l = self.visible_layer().ok_or("输入面板已关闭")?;
            let primary = self.contents(c, l, cx).primary;
            if let Some(a) = primary {
                self.execute(c, a, r, d, w, cx)
            } else {
                Err("请选择下方操作".into())
            }
        }
    }
    pub fn execute(
        &mut self,
        c: &mut Core,
        id: Intent,
        r: Rect,
        d: u8,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        if !c.life.interactive() {
            return Err("会话已暂停或正在保存退出，未执行新操作".into());
        }
        if let Some(result) = self.design_action(c, &id, r, d, w, cx) {
            return result;
        }
        if id == Intent::Exit && !self.can_leave_design() {
            return Ok(());
        }
        if let Intent::Passage(index, page) = id {
            self.turn_passage(index, page);
            return Ok(());
        }
        if let Intent::Draft(op) = id {
            return self.memo_action(c, op, w, cx);
        }
        if let Intent::Show(Sheet::Notes(view)) = &id {
            let target = self.pop().ok_or("来源面板已收起")?.target;
            let focus = self.focused(w, cx);
            let mut next = Layer::new(Sheet::Notes(*view), id.clone(), r, target, focus);
            next.parent_row = true;
            next.keyboard = self.keyboard.take().is_some();
            self.for_shell(w, cx);
            self.stack.push(next);
            if let crate::notebook::View::Edit(f) = *view {
                self.focus_field(f, false, w, cx)
            }
            return Ok(());
        }
        if let Intent::Submit(f) = id
            && let Some(l) = self.pop()
            && let Sheet::Notes(crate::notebook::View::Edit(actual)) = l.what
            && f == actual
        {
            return self.memo_action(c, crate::notebook::Op::Save(f), w, cx);
        }
        if matches!(
            id,
            Intent::SaveNote
                | Intent::Book(
                    crate::library::BookAction::Commit | crate::library::BookAction::Update(_)
                )
        ) && self.notebook.busy()
        {
            return Err("正在保存草稿，请等候回执".into());
        }
        if id == Intent::Exit && self.portal.occupied() {
            return Err("请先合回独立工具，输入和任务均会保留".into());
        }
        if id == Intent::Exit && self.confirm_notes(c, id.clone(), w, cx) {
            return Ok(());
        }
        if matches!(
            id,
            Intent::Panel(_) | Intent::Dock(_) | Intent::Undock | Intent::Float | Intent::OpenAll
        ) {
            return self.set_panel(c, id, r, w, cx);
        }
        if self.portal.active
            && matches!(
                id,
                Intent::Exit
                    | Intent::NewTab
                    | Intent::NewWindow
                    | Intent::Full
                    | Intent::Space(_)
                    | Intent::Switch(_)
            )
        {
            return Err("请从主窗口执行此操作".into());
        }
        if let Intent::Lab(crate::lab::LabAction::Quick(t, _)) = &id
            && self.portal.separate(Tool::Ai)
        {
            let target = *t;
            if let Intent::Lab(a) = id {
                return self.portal.route_quick(target, a);
            }
        }
        if let Intent::Screen(a) = id {
            return self.screen_action(c, a, r, d, w, cx);
        }
        if self.pinned_image() {
            return Err("贴图窗口不控制网页".into());
        }
        let tab = self.context_tab(&c.b).ok_or("工作区没有活动页面")?.clone();
        let tid = tab.id;
        let target = if d > 0 && !(d == 1 && self.surfaces.target().is_some()) {
            self.visible_layer()
                .map(|l| l.target)
                .unwrap_or(tab.target())
        } else {
            tab.target()
        };
        let ws = self.ws;
        match id {
            Intent::Life(op) => return self.life_action(c, op, w, cx),
            Intent::Center(op) => return self.center_action(c, op, r, d, w, cx),
            Intent::Directory(_) => return self.directory_action(c, id, r, w, cx),
            Intent::Search(a) => return self.search_action(c, a, r, d, w, cx),
            Intent::Binding(a) => return self.keys_action(c, a, r, d, w, cx),
            Intent::Screen(_) => unreachable!(),
            Intent::SpaceOp(a) => return self.surface_action(c, a, r, d, w, cx),
            Intent::Book(a) => return self.book_action(c, a, r, d, w, cx),
            Intent::Lab(a) => return self.lab_action(c, a, w, cx),
            Intent::Transfer(crate::transfer::TransferAction::Manage) => {
                return self.transfer_manage(c, r, w, cx);
            }
            Intent::Transfer(a) => return self.transfer_action(c, a, w, cx),
            Intent::Site(a) => return self.site_action(c, a, w, cx),
            Intent::Paragraph(_)
            | Intent::None
            | Intent::Move
            | Intent::Gap(_)
            | Intent::ResizeDock => return Ok(()),
            Intent::Full => {
                self.chrome.full = !w.is_fullscreen();
                self.chrome.top = false;
                self.chrome.web_full = false;
                self.stack.clear();
                w.toggle_fullscreen();
            }
            Intent::Minimize => w.minimize_window(),
            Intent::Maximize => crate::spaces::windows::toggle_maximize(w)?,
            Intent::Exit if self.surfaces.little() => return self.close_lens(c, false, w, cx),
            Intent::Exit => {
                if !self.close_ok
                    && self.surfaces.form.main()
                    && c.allow_tray(self.id, crate::shell::hwnd(w))?
                {
                    return Ok(());
                }
                if self.close_ok || !c.close_risk(self.id) {
                    self.request_exit(c, w, cx)?
                } else {
                    return self.show(c, Sheet::Confirm(Confirm::Exit), Intent::Exit, r, d, w, cx);
                }
            }
            Intent::ToggleHome => {
                self.home.focus = !self.home.focus;
                self.home.editing = false;
                self.home
                    .snow
                    .burst(r.cx(), r.cy(), self.appearance(c, w).0.reduced);
                if self.home.focus {
                    self.focus_field(Field::Home, false, w, cx)
                } else {
                    self.for_shell(w, cx)
                }
            }
            Intent::Focus(f) => {
                self.stack.clear();
                self.focus_field(f, true, w, cx)
            }
            Intent::Submit(f) => return self.submit(c, f, r, d, w, cx),
            Intent::ExtensionButton(i) if d == 0 && i < 2 => {
                return self.extension_button(c, tab.target(), i, r, w, cx);
            }
            Intent::ExtensionButton(_) => return Err("扩展入口已改变".into()),
            Intent::Tool(k) => return self.tool(c, k, r, d, w, cx),
            Intent::Show(what) => {
                return self.show(c, what.clone(), Intent::Show(what), r, d, w, cx);
            }
            Intent::Choose(id) => {
                if c.discarding(id) {
                    return Err("正在等待原页完成回收".into());
                }
                if self.mods.control {
                    if !c.b.selected.insert(id) {
                        c.b.selected.remove(&id);
                    }
                } else {
                    let space = c.b.space(ws).ok_or("工作区已移除")?;
                    let selected = if space.active == id
                        && c.b.prefs.previous_click
                        && c.b
                            .tab(space.previous)
                            .is_some_and(|t| t.workspace == ws || space.split.contains(&t.id))
                        && !c.discarding(space.previous)
                    {
                        space.previous
                    } else {
                        id
                    };
                    c.b.focus_in(ws, selected)?;
                    self.stack.clear();
                    self.for_shell(w, cx);
                    self.to_page = Some(selected);
                    c.changed();
                }
            }
            Intent::Space(id) => return self.switch_project(c, id, d == 0, w, cx),
            Intent::Switch(id) => return self.switch_project(c, id, false, w, cx),
            Intent::NewTab | Intent::Private => {
                let source = (id == Intent::Private
                    || c.b.private(tid)
                    || c.b
                        .space(ws)
                        .is_some_and(|s| s.environment == tab.environment))
                    && tab.workspace == ws;
                let active = c.b.open(
                    ws,
                    HOME,
                    source.then_some(tab.id),
                    id == Intent::Private,
                    true,
                )?;
                self.stack.clear();
                self.home.focus = false;
                self.home.scroll = 0.;
                // Bind the new editor before the first character arrives. A deferred
                // focus could run before the next frame and be undone by the
                // address-bar switch, or accept a character on the old tab.
                if let Some((old, last)) = self.addr.take() {
                    let value = self.text(Field::Address, cx);
                    if value != last {
                        self.keep_address(c, old, value)
                    }
                }
                c.b.focus_in(ws, active)?;
                self.finder.clear();
                self.chrome.active = 0;
                self.pending_focus = None;
                self.addr = Some((active, String::new()));
                self.set(Field::Address, "", w, cx);
                self.focus_field(Field::Address, true, w, cx);
                c.changed()
            }
            Intent::NewWindow => {
                let prior = ws;
                let id = c.b.space_create(
                    &format!("窗口 {}", c.next_window),
                    NewIdentity::Independent,
                    String::new(),
                )?;
                c.b.switch(prior)?;
                self.window(c, id, cx)?;
            }
            Intent::Close(id) if self.lens_focus(id) => return self.close_lens(c, false, w, cx),
            Intent::Close(id) => {
                let tab = c.b.tab(id).ok_or("标签已关闭")?;
                if c.discarding(id) {
                    return Err("正在核对页面状态，暂时无法关闭".into());
                }
                if tab.act.dirty
                    || tab.protected
                    || tab.act.transferring
                    || tab.act.controlled
                    || tab.act.captures > 0
                    || c.lab_holds(id)
                {
                    return self.show(
                        c,
                        Sheet::Confirm(Confirm::Close(id)),
                        Intent::Close(id),
                        r,
                        d,
                        w,
                        cx,
                    );
                }
                let close_window = c.b.prefs.close_last
                    && tab.workspace == ws
                    && self.surfaces.form.main()
                    && c.b.in_space(ws).count() == 1
                    && c.b
                        .workspaces
                        .iter()
                        .filter(|v| v.window == self.id)
                        .count()
                        == 1;
                if close_window {
                    return self.execute(c, Intent::Exit, r, d, w, cx);
                }
                c.close(id, true)?;
                self.stack.clear();
                self.for_shell(w, cx);
                self.to_page = c.b.current(ws).map(|t| t.id)
            }
            Intent::Reopen(i) => {
                let prior = c.b.active;
                let id = c.b.restore_closed(i)?;
                c.b.switch(prior)?;
                return self.activate_owned(c, id, w, cx);
            }
            Intent::Create | Intent::SaveSpace(_) => {
                let name = self.text(Field::Name, cx);
                let name = name.trim();
                if name.is_empty() || name.chars().count() > 80 {
                    return Err("请输入 1 至 80 个字符的工作区名称".into());
                }
                let created = id == Intent::Create;
                let key = match id {
                    Intent::SaveSpace(id) => id,
                    _ => c.b.space_create(
                        name,
                        self.draft.identity.unwrap_or(NewIdentity::Independent),
                        self.text(Field::Line, cx).trim().into(),
                    )?,
                };
                let s = c.b.space_mut(key).ok_or("工作区不存在")?;
                s.name = name.into();
                s.color = SPACE_COLORS[self.draft.color];
                s.icon = ICONS[self.draft.icon].into();
                if created {
                    s.window = self.id;
                    self.ws = key;
                    self.home.focus = false;
                    self.home.scroll = 0.
                }
                c.changed();
                c.flush()?;
                self.stack.clear();
                self.for_shell(w, cx)
            }
            Intent::SpaceWindow(id) => self.window(c, id, cx)?,
            Intent::MoveSpace(id, delta) => {
                let i =
                    c.b.workspaces
                        .iter()
                        .position(|v| v.id == id)
                        .ok_or("工作区已移除")?;
                let j = i
                    .saturating_add_signed(delta as isize)
                    .min(c.b.workspaces.len() - 1);
                c.b.workspaces.swap(i, j);
                c.changed();
            }
            Intent::Quick(i, j) => {
                if self.home.editing {
                    return self.show(c, Sheet::Link(i, j), id, r, d, w, cx);
                }
                let url =
                    c.b.prefs
                        .categories
                        .get(i)
                        .and_then(|g| g.links.get(j))
                        .ok_or("链接已移动")?
                        .url
                        .clone();
                if self.mods.alt {
                    return self.begin_reading(c, target, &url, crate::spaces::Way::Peek, r, w, cx);
                }
                return self.execute(
                    c,
                    Intent::Navigate(
                        url,
                        c.b.prefs.quick_new || self.mods.control || self.mods.shift,
                    ),
                    r,
                    d,
                    w,
                    cx,
                );
            }
            Intent::Bookmark(key) => {
                let item = c
                    .bookmarks
                    .get(&tab.scope())
                    .and_then(|rows| rows.iter().find(|v| v.id == key))
                    .ok_or("书签已移除")?;
                return self.execute(
                    c,
                    Intent::Navigate(item.url.clone(), self.mods.control || self.mods.shift),
                    r,
                    d,
                    w,
                    cx,
                );
            }
            Intent::Navigate(url, new) => {
                let origin = c.b.resolve(target)?;
                if new || origin.act.dirty {
                    c.b.open(
                        target.workspace,
                        &url,
                        Some(target.tab),
                        false,
                        !self.mods.control,
                    )?;
                    c.changed()
                } else {
                    c.navigate(target.tab, &url)?
                }
                self.stack.clear();
                self.for_shell(w, cx);
                self.addr = None
            }
            Intent::Engine(i) => {
                let here = self
                    .visible_layer()
                    .and_then(|l| c.b.space(l.target.workspace))
                    .is_some_and(|t| t.engine.is_some());
                return self.catalog_action(c, crate::search::CatalogOp::Choose(here, i), w, cx);
            }
            Intent::Group(i) => return self.show(c, Sheet::Category(i), id, r, d, w, cx),
            Intent::Net(_)
            | Intent::ChangeRoute(..)
            | Intent::ApplyRoute(_)
            | Intent::AddRoute(_) => return self.network_command(c, id, w, cx),
            Intent::PreviewFile => {
                let Some(Sheet::ExternalFile(path)) = self.stack.last().map(|v| v.what.clone())
                else {
                    return Err("文件请求已过期".into());
                };
                let Some(crate::external::Launch::File(path)) = crate::external::parse(&path)
                else {
                    return Err("无法预览此文档".into());
                };
                self.site_preview_external(c, &path, w, cx)?;
                self.stack.pop();
            }
            Intent::OpenExternal(ws) => {
                let Some(Sheet::External(url)) = self.pop().map(|l| l.what.clone()) else {
                    return Err("本次外部链接已失效".into());
                };
                return self.external_visit(c, ws, &url, "外部链接 · 手动指定".into(), r, w, cx);
            }
            Intent::Pair(ids, stacked) => {
                c.b.pair(ws, ids, stacked)?;
                self.stack.clear();
                c.changed();
            }
            Intent::Unpair => return self.end_temporary_comparison(c, w, cx),
            Intent::SplitToggle(id) => {
                if !self.draft.marks.insert(id) {
                    self.draft.marks.remove(&id);
                }
            }
            Intent::Swap | Intent::SplitDirection => {
                let s = c.b.space_mut(ws).unwrap();
                if matches!(id, Intent::Swap) {
                    s.split.reverse()
                } else {
                    s.stacked = !s.stacked
                }
                self.stack.clear();
                c.changed()
            }

            Intent::FindCase => {
                let layer = self
                    .stack
                    .last_mut()
                    .filter(|l| l.what == Sheet::Tool(Tool::Find))
                    .ok_or("查找窗口已收起")?;
                layer.mode = usize::from(layer.mode == 0);
                self.draft.results = None;
                return self.execute(c, Intent::Find(true), r, d, w, cx);
            }
            Intent::Find(forward) => {
                let q = self.text(Field::Find, cx);
                c.b.resolve(target)?;
                let next = self.draft.results.is_some() && self.draft.query == q;
                self.draft.recent_use = None;
                if q.is_empty() {
                    c.act(target.tab, Action::StopFind)?;
                    self.draft.results = None
                } else {
                    c.host.send(Command::Find {
                        tab: target.tab,
                        text: q.clone(),
                        forward,
                        match_case: self.pop().is_some_and(|l| l.mode == 1),
                        next,
                    })?
                }
                self.draft.query = q;
            }
            Intent::Retry(id) => {
                let t = c.b.tab_mut(id).ok_or("页面已关闭")?;
                if t.act.life == Life::Live
                    && let Some(url) = t.act.retry_url.clone()
                {
                    return c.navigate(id, &url);
                }
                if t.act.non_replayable || t.act.life == Life::Live && !t.act.pending_get {
                    return Err("请求可能提交过数据，为避免重复提交，已停止重放".into());
                }
                let failed = t.act.life == Life::Failed;
                t.act.error.clear();
                if failed {
                    t.act.life = Life::Closing;
                    c.host.send(Command::Close { tab: id })?
                } else if t.live() {
                    c.act(id, Action::Reload)?
                }
                c.repaint()
            }
            Intent::PagePermission(tab, request, allow) => {
                let t = c.b.resolve(target)?;
                if tab != t.id {
                    return Err("权限来源已变化".into());
                }
                c.host.send(Command::Permission {
                    tab,
                    request,
                    doc: t.act.doc,
                    allow,
                })?;
                self.stack.clear();
                self.to_page = Some(tab)
            }
            Intent::Flip(flag) => {
                if c.b.private(target.tab) {
                    return Err("请在普通窗口调整全局偏好".into());
                }
                return c.configure(
                    self.id,
                    crate::configuration::Receipt {
                        label: "已保存偏好",
                        ..Default::default()
                    },
                    move |b| {
                        let p = &mut b.prefs;
                        macro_rules! flip {
                            ($x:expr) => {
                                $x = !$x
                            };
                        }
                        match flag {
                            Flag::Restore => flip!(p.restore),
                            Flag::Background => flip!(p.background),
                            Flag::CloseLast => flip!(p.close_last),
                            Flag::DoubleClose => {
                                flip!(p.double_close);
                                if p.double_close {
                                    p.previous_click = false
                                }
                            }
                            Flag::Previous => {
                                flip!(p.previous_click);
                                if p.previous_click {
                                    p.double_close = false
                                }
                            }
                            Flag::Stats => flip!(p.local_stats),
                            Flag::Pressure => flip!(p.pressure_sleep),
                            Flag::Idle => {
                                p.idle_minutes = match p.idle_minutes {
                                    0 => 15,
                                    15 => 30,
                                    30 => 60,
                                    _ => 0,
                                }
                            }
                            _ => return Err("请先打开布局或外观".into()),
                        }
                        Ok(())
                    },
                );
            }
            Intent::Pick(k) => {
                match k {
                    Pick::Icon(i) => self.draft.icon = i % ICONS.len(),
                    Pick::Color(i) => self.draft.color = i % SPACE_COLORS.len(),
                    Pick::Identity(v) => self.draft.identity = Some(v),
                    Pick::Zoom(amount) => {
                        let tab = c.b.tab_mut(tid).unwrap();
                        let current = if tab.act.zoom == 0 { 100 } else { tab.act.zoom };
                        let percent = if amount == 0 {
                            100
                        } else {
                            current.saturating_add_signed(amount).clamp(40, 300)
                        };
                        c.host.send(Command::Zoom { tab: tid, percent })?;
                        tab.act.zoom = percent;
                        if !c.b.private(tid) {
                            c.b.prefs
                                .site_zoom
                                .insert(navigation::host(&c.b.tab(tid).unwrap().url), percent);
                        }
                    }
                    _ => return Err("此选项当前不可用".into()),
                }
                c.changed();
            }
            Intent::GroupSave(_) | Intent::LinkSave(..) | Intent::UndoLinks => {
                return self.directory_action(c, id, r, w, cx);
            }
            Intent::Grant(..) | Intent::Reject(_) | Intent::Bridge(_) | Intent::Decide(..) => {
                self.agent_command(c, id, w, cx)?
            }
            Intent::Takeover(id) => {
                c.grant_end(id);
                self.say("已停止授权");
                c.repaint()
            }
            Intent::Copy(text) => {
                cx.write_to_clipboard(g::ClipboardItem::new_string(text));
                self.say("已复制")
            }
            Intent::SaveNote | Intent::SaveStar => {
                let t = c.b.resolve(target)?;
                let note = id == Intent::SaveNote;
                let kind = if note { Kind::Note } else { Kind::Bookmark };
                let mut row = record(t, kind);
                let field = crate::library::memo(target);
                if note {
                    row.body = self.text(field, cx);
                    if self.books.writing.values().any(|(f, _)| *f == field) {
                        return Err("这条笔记正在保存".into());
                    }
                    if !t.durable() {
                        row.url.clear();
                        row.title = "本机笔记".into()
                    }
                    if row.body.trim().is_empty() {
                        return Err("请先写下笔记".into());
                    }
                    if t.internal() {
                        row.title = row.body.chars().take(40).collect();
                    }
                } else {
                    row.title = self.text(Field::Title, cx);
                    row.folder = self.text(Field::Folder, cx);
                    row.url = navigation::checked_web(&self.text(Field::Url, cx))?;
                    if !persistable_url(&row.url) {
                        return Err("含临时凭据的网址不能固定为书签".into());
                    }
                }
                let body = row.body.clone();
                let op = c.save(self.id, row)?;
                if note {
                    self.books.writing.insert(op, (field, body));
                } else {
                    self.stack.clear()
                }
            }
            Intent::Excerpt => {
                if c.b.private(target.tab) {
                    return Err("无痕页不会保存摘录".into());
                }
                c.page(self.id, target, PageAction::Capture, Purpose::Excerpt, 0)?;
            }
            Intent::RecordOpen(key) | Intent::Visit(key) => {
                let s = c.b.resolve(target)?.scope();
                if let Intent::RecordOpen(_) = id {
                    return self.show(c, Sheet::Record(key), id, r, d, w, cx);
                }
                let row = self
                    .local_record(s, key)
                    .ok()
                    .or_else(|| c.bookmarks.get(&s)?.iter().find(|r| r.id == key))
                    .ok_or("记录已更新，请重试")?
                    .clone();
                let anchor =
                    serde_json::from_str::<serde_json::Value>(&row.anchor).unwrap_or_default();
                let scroll = anchor["scroll"]
                    .as_i64()
                    .unwrap_or(row.position)
                    .clamp(0, i32::MAX as i64) as i32;
                let text = if row.kind == Kind::Excerpt {
                    row.body
                } else {
                    String::new()
                };
                self.follow_source(c, target, &row.url, text, scroll)?;
            }
            Intent::SaveSession => {
                if self.parking.is_some() || c.parking_count(self.id) > 0 {
                    return Err("已在保存现场".into());
                }
                let key = c.b.checkpoint(
                    ws,
                    &tab.display().chars().take(55).collect::<String>(),
                    None,
                    &HashSet::new(),
                )?;
                self.draft.last_snapshot = Some(key);
                c.changed();
                c.flush()?;
                self.say("已建立工作现场，正在写入本机")
            }
            Intent::Checkpoint => {
                if self.parking.is_some() || c.parking_count(self.id) > 0 {
                    return Err("已在保存现场".into());
                }
                let trail = c.b.trail(ws)?;
                let temporary = c.b.private(tid) || !tab.durable();
                self.checkpoints.insert(ws, trail);
                self.say(if temporary {
                    "仅本次会话可返回出发页"
                } else {
                    "已记录本轮出发页和阅读位置"
                });
                self.stack.clear();
            }
            Intent::Park => {
                if self.parking.is_some() || c.parking_count(self.id) > 0 {
                    self.say("正在保存同一份现场");
                    return Ok(());
                }
                let trail = self
                    .checkpoints
                    .get(&ws)
                    .cloned()
                    .ok_or("请先记录本轮出发页")?;
                let root = c.b.resolve(trail.root)?;
                if c.b.private(root.id) || !root.durable() {
                    self.return_origin(c, &trail)?;
                    self.say("已返回，临时页面仅在本次运行中保留");
                    self.checkpoints.remove(&ws);
                } else {
                    let mut request = c.b.park_request(&trail)?;
                    c.changed();
                    if let Err(e) = c.flush() {
                        c.b.sessions.retain(|s| s.id != request.session);
                        c.changed();
                        return Err(e);
                    }
                    request.version = c.persist;
                    self.parking = Some(request);
                    self.say("正在保存现场，确认写入后才收起页面")
                }
            }
            Intent::Resume(key, copy) => {
                if self.parking.is_some() || c.parking_count(self.id) > 0 {
                    return Err("请等待当前现场写入".into());
                }
                let ws = c.b.resume(key, copy)?;
                if copy {
                    c.b.space_mut(ws).unwrap().window = self.id
                }
                let owner = c.b.space(ws).ok_or("现场工作区已移除")?.window;
                if self.id == owner {
                    self.ws = ws;
                    self.to_page = c.b.current(ws).map(|t| t.id)
                } else {
                    c.notify(owner, Notice::Switch(ws))
                }
                c.changed();
                self.stack.clear();
            }
            Intent::Archive(id) => {
                let prev = c.b.active;
                let restored = c.b.restore_archive(id)?;
                c.b.switch(prev)?;
                return self.activate_owned(c, restored, w, cx);
            }
            Intent::RestoreSpace(key) => {
                c.b.restore_space(key, self.id)?;
                self.ws = key;
                self.stack.clear();
                c.changed();
                c.flush()?;
                self.say("工作区已恢复，仍使用原来的浏览环境")
            }
            Intent::Tab(id, op) => self.tab_action(c, id, op, r, d, w, cx)?,
            Intent::Accept(op) => self.accept(c, op, w, cx)?,
            Intent::Mode(value) => {
                if let Some(l) = self
                    .stack
                    .last_mut()
                    .or_else(|| self.dock.as_mut().map(|v| &mut v.1))
                {
                    l.mode = value;
                    l.scroll = 0.;
                    l.board = Default::default();
                }
            }
            _ => return Err("该操作当前不可用，原有内容保留".into()),
        }
        Ok(())
    }
    pub fn return_origin(&mut self, c: &mut Core, trail: &Trail) -> Fallible {
        let t = c.b.resolve(trail.root)?;
        if t.url != trail.origin {
            return Err("出发页已更新，未移动当前选择".into());
        }
        let locate = !t.internal() && !t.act.loading && t.act.life == Life::Live;
        c.b.focus_in(trail.root.workspace, trail.root.tab)?;
        self.ws = trail.root.workspace;
        self.stack.clear();
        self.to_page = Some(trail.root.tab);
        c.changed();
        if locate {
            c.page(
                self.id,
                trail.root,
                PageAction::Locate {
                    text: String::new(),
                    scroll: trail.offset,
                },
                Purpose::Locate,
                0,
            )?;
        }
        Ok(())
    }
    fn window(&mut self, c: &mut Core, ws: Id, cx: &mut Cx) -> Fallible {
        let id = c.reserve_window(crate::spaces::WindowForm::Main, self.id);
        if let Err(e) = self.send_workspace(c, ws, id, cx) {
            c.boxes.remove(&id);
            c.hosts.detach(id);
            return Err(e);
        }
        let shared = self.shared.clone();
        cx.defer(move |cx| crate::shell::open(shared, id, ws, false, cx));
        Ok(())
    }
    pub fn send_workspace(&mut self, c: &mut Core, ws: Id, id: Id, cx: &Cx) -> Fallible {
        if self.has_notes(ws, cx) {
            return Err("请先保存或处理该工作区的笔记草稿".into());
        }
        if self.portal.occupied() {
            return Err("请先合回独立工具，输入和任务均会保留".into());
        }
        if !c.hosts.form(id).main() || c.b.space(ws).is_none_or(|s| s.window != self.id) {
            return Err("工作区已经移动".into());
        }
        if c.b
            .workspaces
            .iter()
            .all(|s| s.id == ws || s.window != self.id)
        {
            return Err("请保留本窗口的最后一个工作区".into());
        }
        if c.b
            .tabs
            .iter()
            .any(|v| v.workspace == ws && (v.transient.is_some() || c.discarding(v.id)))
        {
            return Err("请先收回查阅页或等候回收结束".into());
        }
        let owns = c.b.in_space(ws).map(|t| t.id).collect::<HashSet<_>>();
        for &id in &owns {
            c.grant_end(id)
        }
        let pairs =
            c.b.workspaces
                .iter()
                .filter(|v| v.id == ws || v.split.iter().any(|k| owns.contains(k)))
                .map(|v| v.id)
                .collect::<Vec<_>>();
        for key in pairs {
            c.b.unpair(key)?
        }
        c.b.space_mut(ws).ok_or("工作区已移除")?.window = id;
        if self.ws == ws {
            self.ws =
                c.b.workspaces
                    .iter()
                    .find(|s| s.window == self.id)
                    .unwrap()
                    .id;
            c.b.switch(self.ws)?;
        }
        self.stack.clear();
        c.changed();
        Ok(())
    }
    fn tab_action(
        &mut self,
        c: &mut Core,
        id: Id,
        op: TabAction,
        r: Rect,
        d: u8,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let t = c.b.tab(id).ok_or("目标标签已关闭")?.clone();
        match op {
            TabAction::Duplicate => {
                c.b.duplicate(id)?;
            }
            TabAction::Sleep => c.sleep(id)?,
            TabAction::Pin(tier) => {
                if tier != Tier::Today && (!t.durable() || c.b.private(id)) {
                    return Err("无痕页和不可重放网址不会固定到会话".into());
                }
                let t = c.b.tab_mut(id).unwrap();
                t.tier = tier;
                if tier != Tier::Favorite {
                    t.follows = false
                }
                if tier == Tier::Today {
                    t.start.clear()
                } else if t.start.is_empty() {
                    t.start = t.url.clone()
                }
            }
            TabAction::Protect => c.b.tab_mut(id).unwrap().protected = !t.protected,
            TabAction::Select => {
                if !c.b.selected.insert(id) {
                    c.b.selected.remove(&id);
                } else {
                    self.surfaces.last_selected = Some(id)
                }
            }
            TabAction::Mute => c.act(
                id,
                if t.act.muted {
                    Action::Unmute
                } else {
                    Action::Mute
                },
            )?,
            TabAction::Rename => {
                c.b.tab_mut(id).unwrap().label = self
                    .text(Field::Title, cx)
                    .trim()
                    .chars()
                    .take(128)
                    .collect()
            }
            TabAction::Back => c.act(id, Action::Back)?,
            TabAction::Forward => c.act(id, Action::Forward)?,
            TabAction::Reload => c.act(id, Action::Reload)?,
            TabAction::Save => c.act(id, Action::Save)?,
            TabAction::Source => c.act(id, Action::Source)?,
            TabAction::Reset => {
                if t.start.is_empty() {
                    return Err("没有记录常驻起点".into());
                }
                c.navigate(id, &t.start)?;
            }
            TabAction::Copy | TabAction::LinkClean => {
                cx.write_to_clipboard(g::ClipboardItem::new_string(
                    if op == TabAction::LinkClean {
                        navigation::clean(&t.url)
                    } else {
                        t.url
                    },
                ));
                self.say("链接已复制")
            }
            TabAction::Return => {
                let source = t.source.ok_or("未找到出发页")?;
                return self.activate_owned(c, source, w, cx);
            }
            TabAction::ToSplit => {
                c.b.pair(self.ws, vec![c.b.current(self.ws).unwrap().id, id], false)?
            }
            TabAction::Archive => c.archive(id)?,
            TabAction::CloseLeft
            | TabAction::CloseRight
            | TabAction::CloseOthers
            | TabAction::CloseSame => {
                let mut list = c.b.in_space(t.workspace).collect::<Vec<_>>();
                list.sort_by_key(|v| v.tier);
                let index = list.iter().position(|v| v.id == id).ok_or("标签顺序变化")?;
                let ids = list
                    .iter()
                    .enumerate()
                    .filter(|(i, v)| {
                        v.id != id
                            && v.can_park()
                            && match op {
                                TabAction::CloseLeft => *i < index,
                                TabAction::CloseRight => *i > index,
                                TabAction::CloseSame => {
                                    v.environment == t.environment
                                        && v.url == t.url
                                        && !c.lab_holds(v.id)
                                }
                                _ => true,
                            }
                    })
                    .map(|(_, v)| v.id)
                    .collect::<Vec<_>>();
                if ids.is_empty() {
                    return Err("没有可关闭的同组标签，已保护的页面会保留".into());
                }
                return self.preview_group(c, ids, crate::spaces::tabs::Batch::Close, r, d, w, cx);
            }
        }
        self.stack.clear();
        c.changed();
        Ok(())
    }
    fn accept(&mut self, c: &mut Core, confirm: Confirm, w: &mut Window, cx: &mut Cx) -> Fallible {
        let layer = self
            .pop()
            .filter(|v| v.what == Sheet::Confirm(confirm.clone()))
            .ok_or("确认目标已失效")?;
        let scope = Scope {
            workspace: layer.target.workspace,
            environment: layer.target.environment,
        };
        match confirm {
            Confirm::CloseLens(id) if self.lens_focus(id) => {
                return self.close_lens(c, true, w, cx);
            }
            Confirm::Close(id) => c.close(id, true)?,
            Confirm::Exit => return self.request_exit(c, w, cx),
            Confirm::KeyReset => {
                c.b.prefs.shortcuts = Default::default();
                c.b.prefs.desktop_key = false
            }
            Confirm::RemoveLink(..) | Confirm::RemoveGroup(_) | Confirm::ResetDirectory => {
                return self.directory_action(c, Intent::Accept(confirm), layer.fallback, w, cx);
            }
            Confirm::ResetStats => {
                return c.configure(
                    self.id,
                    crate::configuration::Receipt {
                        label: "本机统计已清空",
                        close: Some(layer.since),
                        ..Default::default()
                    },
                    |b| {
                        b.totals = Default::default();
                        Ok(())
                    },
                );
            }
            Confirm::ClearHistory => {
                let op = c.ticket();
                c.store.run(self.id, op, move |store| {
                    store
                        .clear_history(scope)
                        .map(|n| Update::Cleared(scope, n))
                        .map_err(|e| e.to_string())
                })?;
                // Do not re-insert the current document on an already queued load completion.
                for t in c.b.tabs.iter_mut().filter(|t| t.scope() == scope) {
                    t.act.history_doc = t.act.doc
                }
            }
            Confirm::DeleteSession(id) => c.b.sessions.retain(|s| s.id != id),
            Confirm::RemoveSpace(key) => {
                if c.skin.saving() {
                    return Err("请先等候显示配置保存".into());
                }
                if self.has_notes(key, cx) {
                    return Err("原工作区有未保存笔记，请先保存或处理草稿".into());
                }
                if self.parking.is_some() || c.parking_count(self.id) > 0 {
                    return Err("请等待当前现场写入".into());
                }
                if c.b
                    .tabs
                    .iter()
                    .any(|t| t.workspace == key && t.transient.is_some())
                {
                    return Err("请先收回该工作区的查阅页或小窗".into());
                }
                let backup = c.b.prepare_removal(key, self.id)?;
                let env = c.b.space(key).unwrap().environment;
                let temporary = c.b.env(env).is_none_or(|e| e.private);
                let ids = c.b.in_space(key).map(|t| t.id).collect::<Vec<_>>();
                for id in ids {
                    c.close(id, false)?
                }
                c.transfer_revoke_workspace(key);
                c.lab_revoke_workspace(key);
                c.b.finish_removal(key, backup);
                self.checkpoints.remove(&key);
                if temporary {
                    c.b.environments.retain(|e| e.id != env);
                    c.release_private(env)?;
                }
                if self.ws == key {
                    self.ws =
                        c.b.workspaces
                            .iter()
                            .find(|s| s.window == self.id)
                            .ok_or("缺少接收工作区")?
                            .id;
                }
                c.b.switch(self.ws)?;
                self.say(if temporary {
                    "临时工作区已关闭"
                } else {
                    "已移至工作区回收站，可在工作区列表中恢复"
                });
            }
            _ => return Err("此操作需要重新核对目标".into()),
        }
        self.stack.clear();
        c.changed();
        Ok(())
    }
}
