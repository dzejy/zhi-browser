use super::*;
impl Core {
    pub fn hotkeys_poll(&mut self) {
        if self.hotkeys.retry
            || self
                .hotkeys
                .last_check
                .is_none_or(|t| t.elapsed().as_millis() >= 160)
        {
            self.hotkeys.last_check = Some(std::time::Instant::now());
            let keys = self.lab_keys();
            if let Err(e) = self.hotkeys.configure(&self.b.prefs.shortcuts, keys) {
                self.error(0, e)
            }
        }
        let (changed, queue) = self.hotkeys.poll();
        if changed {
            self.repaint()
        }
        for signal in queue {
            let direct = self
                .hosts
                .handles
                .iter()
                .find(|&(_, &h)| h == signal.origin.hwnd)
                .map(|(&k, _)| k);
            let win = direct.unwrap_or_else(|| {
                self.b
                    .space(self.b.active)
                    .map(|s| s.window)
                    .unwrap_or_else(|| self.first_window())
            });
            self.notify(win, Notice::Hotkey(signal))
        }
    }
}
impl Shell {
    pub fn command_for(&mut self, c: &Core, id: &str) -> Fallible<Intent> {
        let b = &c.b;
        let t = self.context_tab(b).ok_or("请先选择工作区")?;
        let lens = self.lens_focus(t.id);
        let main = self.surfaces.form.main();
        let tab = t.id;
        let field = if lens { Field::Lens } else { Field::Address };
        let clip = |i| Intent::SpaceOp(Op::Clipboard(i));
        if let Some(n) = id
            .strip_prefix("space:switch:")
            .and_then(|s| s.parse::<usize>().ok())
        {
            let ws = b
                .workspaces
                .iter()
                .filter(|v| v.window == self.id)
                .nth(n.saturating_sub(1))
                .ok_or("没有此序号的工作区")?;
            return Ok(Intent::Switch(ws.id));
        }
        if let Some(index) = id.strip_prefix("tab:switch:") {
            let mut tabs = b.in_space(self.ws).collect::<Vec<_>>();
            tabs.sort_by_key(|v| v.tier);
            let selected = if index == "last" {
                tabs.last()
            } else {
                tabs.get(index.parse::<usize>().unwrap_or(1).saturating_sub(1))
            };
            return Ok(Intent::SpaceOp(Op::Group(GroupOp::Jump(
                selected.ok_or("此工作区没有该标签")?.id,
            ))));
        }
        let a = match id {
            "tab:new" if lens => Intent::SpaceOp(Op::Promote),
            "tab:new" if b.prefs.shortcuts.floating_new => Intent::Search(crate::search::Op::New),
            "tab:new" => Intent::NewTab,
            "tab:close" => Intent::Close(tab),
            "tab:search" => Intent::Tool(Tool::Tabs),
            "tab:restore" => Intent::Reopen(0),
            "tab:incognito-new" => Intent::Private,
            "tab:next" | "tab:prev" | "tab:switch-left" | "tab:switch-right" => {
                return Ok(self.cycle_tabs(
                    c,
                    tab,
                    matches!(id, "tab:prev" | "tab:switch-left"),
                    matches!(id, "tab:next" | "tab:prev") && b.prefs.hands.old_order,
                ));
            }
            "nav:back" => Intent::Tool(Tool::Back),
            "nav:forward" => Intent::Tool(Tool::Forward),
            "nav:reload" | "nav:reload-alt" => act(KeyAction::Reload(false)),
            "nav:hard-reload" => act(KeyAction::Reload(true)),
            "nav:stop" => act(KeyAction::Stop),
            "nav:home" => Intent::Tool(Tool::Home),
            "page:find" => Intent::Tool(Tool::Find),
            "page:zoom-in" => Intent::Pick(Pick::Zoom(10)),
            "page:zoom-out" => Intent::Pick(Pick::Zoom(-10)),
            "page:zoom-reset" => Intent::Pick(Pick::Zoom(0)),
            "page:fullscreen" => Intent::Full,
            "page:print" => Intent::Tool(Tool::Print),
            "page:view-source" => Intent::Tab(tab, TabAction::Source),
            "address:focus" | "address:focus-alt" => Intent::Focus(field),
            "bookmark:add" => Intent::Tool(Tool::Star),
            "bookmark:manage" | "bookmark:manage-alt" => Intent::Tool(Tool::Bookmarks),
            "bookmark:bar-toggle" => Intent::Flip(Flag::Bookmarks),
            "devtools:toggle" | "devtools:toggle-alt" | "devtools:console" => {
                Intent::Tool(Tool::Dev)
            }
            "browser:history" => Intent::Tool(Tool::History),
            "browser:downloads" => Intent::Tool(Tool::Downloads),
            "browser:settings" => Intent::Tool(Tool::Settings),
            "browser:shortcuts" => Intent::Show(Sheet::Keyboard),
            "ai:toggle" => Intent::Tool(Tool::Ai),
            "screenshot:capture" => Intent::Tool(Tool::Screenshot),
            "screenshot:pin" => Intent::Screen(crate::screen::Op::Pin),
            "screenshot:long" => Intent::Screen(crate::screen::Op::Long),
            "command-palette:toggle" => Intent::Tool(Tool::Command),
            "quick-note:toggle" => Intent::Tool(Tool::Note),
            "tab:hibernate-others" => Intent::SpaceOp(Op::Hibernate(self.ws)),
            "translate:page" => Intent::Tool(Tool::Translate),
            "reader:toggle" => Intent::Tool(Tool::Read),
            "proxy:toggle" => Intent::Tool(Tool::Proxy),
            "darkmode:toggle" => Intent::Tool(Tool::Dark),
            "browser:file" => Intent::SpaceOp(Op::Files),
            "browser:window" if lens => Intent::SpaceOp(Op::Promote),
            "browser:window" => Intent::NewWindow,
            "browser:help" => Intent::Tool(Tool::Help),
            "browser:privacy" => Intent::Tool(Tool::Privacy),
            "browser:style" => Intent::Pick(Pick::Style),
            "browser:desktop" => Intent::SpaceOp(Op::Desktop),
            "browser:settings-help" => Intent::Show(Sheet::Interactions),
            "page:copy-plain" => clip(0),
            "page:copy-clean" => clip(1),
            "page:copy-title" => clip(2),
            "page:copy-md" => clip(3),
            "page:save" => Intent::Tab(tab, TabAction::Save),
            "page:pdf" => Intent::SpaceOp(Op::Pdf),
            "tab:actions" => match self.keyboard.as_ref().map(|k| k.action.clone()) {
                Some(Intent::Space(id)) => Intent::Show(Sheet::Space(id)),
                Some(Intent::Choose(id) | Intent::Close(id)) => Intent::Show(Sheet::Tab(id)),
                Some(Intent::Tool(k)) => Intent::Show(Sheet::MenuItem(k)),
                Some(Intent::Bookmark(id)) => Intent::Show(Sheet::Record(id)),
                Some(Intent::Quick(i, j)) => Intent::Show(Sheet::Link(i, j)),
                _ if lens => Intent::Tool(Tool::Windows),
                _ => Intent::Show(Sheet::Tab(tab)),
            },
            "tab:mute" => Intent::Tool(Tool::Sound),
            "address:search" => Intent::Focus(if lens || !self.grid.search.visible() {
                field
            } else {
                Field::Search
            }),
            "space:previous" => Intent::SpaceOp(Op::PreviousSpace),
            "space:split" if lens && main => Intent::SpaceOp(Op::Compare),
            "space:split" => Intent::Tool(Tool::Split),
            "space:map" => Intent::Show(Sheet::Spaces),
            "space:favorite" => Intent::Show(Sheet::Collections(TabSection::Favorites)),
            "space:preview" if !t.internal() => Intent::SpaceOp(Op::OpenCopy(Way::Peek)),
            "space:little" => Intent::SpaceOp(Op::BlankLittle),
            "space:preview" | "space:window" => Intent::Tool(Tool::Windows),
            "session:all" => Intent::Tool(Tool::Time),
            "research:library" => Intent::Tool(Tool::Library),
            "tasks:all" => Intent::Tool(Tool::Tasks),
            "agent:open" => Intent::Tool(Tool::Agent),
            "space:immersive" => Intent::Flip(Flag::Immersive),
            "system:performance" => Intent::Tool(Tool::Performance),
            "system:layout" => Intent::Tool(Tool::Layout),
            "system:themes" => Intent::Tool(Tool::Theme),
            "system:rules" => Intent::Tool(Tool::Rules),
            "tab:menu" => Intent::Tool(Tool::Menu),
            _ => return Err("此命令已失效".into()),
        };
        Ok(a)
    }
    pub fn trigger_command(&mut self, id: &str, w: &mut Window, cx: &mut Cx) -> bool {
        let shared = self.shared.clone();
        let resolved = {
            let c = shared.borrow();
            self.command_for(&c, id)
        };
        match resolved {
            Ok(action) => {
                if matches!(action, Intent::None) {
                    return true;
                }
                if matches!(action, Intent::Focus(Field::Address | Field::Search))
                    && !self.grid.title.visible()
                {
                    self.chrome.top = true;
                    if let Intent::Focus(f) = action {
                        self.pending_focus = Some(f);
                        self.stack.clear();
                        cx.notify();
                        return true;
                    }
                }
                let anchor = if id == "tab:actions" {
                    self.keyboard
                        .as_ref()
                        .map(|k| self.anchor(&k.action))
                        .or_else(|| {
                            self.context_tab(&shared.borrow().b)
                                .map(|t| self.anchor(&Intent::Choose(t.id)))
                        })
                        .unwrap_or_else(|| self.fallback())
                } else {
                    self.anchor(&action)
                };
                self.mods = g::Modifiers::default();
                self.run(action, anchor, 0, w, cx);
            }
            Err(e) => {
                self.say(e);
                cx.notify()
            }
        }
        true
    }
    pub fn resolve_keys(
        &mut self,
        k: &str,
        ctrl: bool,
        shift: bool,
        alt: bool,
        repeat: bool,
        w: &mut Window,
        cx: &mut Cx,
    ) -> bool {
        let s = chord(k, ctrl, alt, shift);
        let shared = self.shared.clone();
        if self.focused(w, cx) == Some(Field::Chord)
            && k != "enter"
            && k != "escape"
            && (ctrl || alt || k.starts_with('f'))
            && !matches!(k, "control" | "shift" | "alt")
        {
            match canonical(&s) {
                Ok(value) => self.set(Field::Chord, value, w, cx),
                Err(e) => self.say(e),
            }
            cx.notify();
            return true;
        }
        let action = {
            let c = shared.borrow();
            let table = &c.b.prefs.shortcuts;
            table.lookup(&s).or_else(|| match s.as_str() {
                "contextmenu" => Some("tab:actions"),
                "ctrl+shift+=" => table.lookup("ctrl+=").filter(|&v| v == "page:zoom-in"),
                "ctrl+f5" if table.lookup("f5") == Some("nav:reload-alt") => {
                    Some("nav:hard-reload")
                }
                _ => None,
            })
        };
        if let Some(action) = action {
            if repeat
                && !matches!(
                    action,
                    "page:zoom-in"
                        | "page:zoom-out"
                        | "tab:next"
                        | "tab:prev"
                        | "tab:switch-left"
                        | "tab:switch-right"
                )
            {
                return true;
            }
            return self.trigger_command(action, w, cx);
        }
        if ctrl
            && alt
            && !shift
            && !repeat
            && self.focused(w, cx).is_none()
            && self.stack.is_empty()
            && let Some(a) = self.lab_shortcut(k)
        {
            let r = self.anchor(&Intent::Tool(Tool::Ai));
            self.run(a, r, 0, w, cx);
            return true;
        }
        false
    }
    pub fn registered_key(&mut self, signal: Signal, w: &mut Window, cx: &mut Cx) -> Fallible {
        let shared = self.shared.clone();
        let Some(origin) = Origin::current().filter(|v| *v == signal.origin) else {
            return Ok(());
        };
        if !shared
            .borrow()
            .b
            .prefs
            .shortcuts
            .global
            .contains(&signal.id)
        {
            return Ok(());
        }
        let owned = origin.pid == std::process::id();
        if owned && origin.hwnd != crate::shell::hwnd(w) {
            return Ok(());
        }
        if !owned
            && matches!(
                signal.id.as_str(),
                "command-palette:toggle" | "browser:desktop"
            )
        {
            return self.desktop_external(&mut shared.borrow_mut(), origin, signal.text, w, cx);
        }
        if self.stack.last().is_some_and(|l| l.what.modal())
            || self
                .focused(w, cx)
                .is_some_and(|f| self.edits.get(&f).is_some_and(|v| v.read(cx).composing()))
        {
            return Ok(());
        }
        if !owned {
            let mut c = shared.borrow_mut();
            let index = CATALOG
                .iter()
                .position(|v| v.0 == signal.id)
                .ok_or("快捷键已取消")?;
            self.show(
                &mut c,
                Sheet::Global(index),
                Intent::None,
                self.fallback(),
                0,
                w,
                cx,
            )?;
            if !cfg!(feature = "qa") {
                w.activate_window()
            }
        } else {
            self.trigger_command(&signal.id, w, cx);
        }
        Ok(())
    }
}
