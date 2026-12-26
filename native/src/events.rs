use crate::spaces::{Op, Way};
use crate::{
    geometry::rect,
    model::*,
    navigation::{self},
    prefs::Tool,
    runtime::{Notice, Purpose, flag, number, string},
    shell::{Cx, Shell},
    storage::Update,
    ui::*,
};
use gpui::{self as g, MouseButton, Window};
use std::time::{Duration, Instant};
use zhi_data::{Capture, Kind};
use zhi_engine::{Command, PageAction};
fn xy(point: g::Point<g::Pixels>) -> (f32, f32) {
    (point.x.into(), point.y.into())
}

// A click to start editing is not an explicit request to export a secret.
// OAuth redirects can put credentials in either the query or the fragment.
fn allow_address_autocopy(address: &str, private: bool) -> bool {
    if private {
        return false;
    }
    let Ok(url) = url::Url::parse(address) else {
        return false;
    };
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return false;
    }
    let fragment = url
        .fragment()
        .unwrap_or_default()
        .split('?')
        .flat_map(|part| url::form_urlencoded::parse(part.as_bytes()));
    !url.query_pairs()
        .chain(fragment)
        .any(|(key, _)| {
            matches!(
                key.to_ascii_lowercase().replace('-', "_").as_str(),
                "password" | "secret" | "client_secret" | "api_key" | "apikey" | "access_key"
                    | "authorization" | "auth" | "code" | "token" | "access_token" | "id_token"
                    | "refresh_token" | "session" | "sig" | "signature" | "x_amz_signature"
                    | "x_goog_signature"
            )
        })
}
impl Shell {
    pub fn down(&mut self, e: &g::MouseDownEvent, w: &mut Window, cx: &mut Cx) {
        self.mods = e.modifiers;
        self.last_action = Instant::now();
        self.mouse = xy(e.position);
        if self.studio_down(e, w, cx) {
            cx.stop_propagation();
            return;
        }
        if self.finder.inline_field().is_some()
            && !self.finder.inline.contains(self.mouse.0, self.mouse.1)
        {
            let explicit = self
                .hit(self.mouse)
                .is_some_and(|h| h.action.outside_suggestions());
            self.hide_inline();
            cx.notify();
            if !explicit {
                cx.stop_propagation();
                return;
            }
        }
        self.pressed = None;
        self.keyboard = None;
        self.surfaces.drag = None;
        self.surfaces.right_scrolled = false;
        let Some(hit) = self.hit(self.mouse) else {
            if !self.stack.is_empty() {
                self.dismiss(true, w, cx);
                cx.stop_propagation();
            } else {
                self.for_shell(w, cx)
            }
            cx.notify();
            return;
        };
        if let Some(l) = &mut self.surfaces.lens
            && l.dock.is_some()
        {
            l.active = l.bounds.contains(self.mouse.0, self.mouse.1) || hit.depth >= 2 && l.active;
        }
        self.using_dock = hit.depth == 1 && self.dock.is_some();
        if self.passage_down(&hit.action, e, w, cx) {
            cx.stop_propagation();
            return;
        }
        if matches!(hit.action, Intent::Move) && e.button == MouseButton::Left {
            if e.click_count >= 2 {
                let blank = !self.portal.active
                    && self.chrome.tab_box.contains(self.mouse.0, self.mouse.1)
                    && self.shared.borrow().b.prefs.hands.double_empty;
                if blank {
                    let shared = self.shared.clone();
                    let mut c = shared.borrow_mut();
                    let gesture =
                        c.b.prefs
                            .hands
                            .right_drag
                            .get("blank")
                            .copied()
                            .unwrap_or(crate::spaces::Gesture::New);
                    if let Some(target) = self.context_tab(&c.b).map(Tab::target)
                        && let Err(e) = self.perform_gesture(&mut c, target, hit.r, gesture, w, cx)
                    {
                        self.say(e)
                    }
                    cx.notify()
                } else if let Err(error) = crate::spaces::windows::toggle_maximize(w) {
                    self.say(error);
                    cx.notify()
                }
            } else {
                w.start_window_move()
            }
            return;
        }
        if let Intent::Focus(field) = hit.action {
            if e.button != MouseButton::Left || hit.depth == 0 && self.surfaces.overlay() {
                return;
            }
            if hit.depth == 0 && !self.stack.is_empty() {
                if self
                    .stack
                    .iter()
                    .any(|l| l.what.modal() || l.bounds.contains(self.mouse.0, self.mouse.1))
                {
                    return;
                }
                self.dismiss(true, w, cx);
                if !self.stack.is_empty() {
                    return;
                }
            }
            // The click wins over delayed focus restoration from a dismissed
            // tool or navigation. Keep the caret/selection set by TextInput.
            self.pending_focus = None;
            self.keyboard = None;
            // The editor itself only covers the text inset. On padding or
            // a newly closed popover the root GPUI element otherwise takes
            // focus back during the default bubble handler.
            w.prevent_default();
            self.take_keyboard(w);
            self.editor(field, cx)
                .update(cx, |i, cx| i.activate_pointer(e, w, cx));
            cx.notify();
            return;
        }
        self.pressed = Some(Press {
            hit,
            pos: self.mouse,
            button: e.button,
            drag: false,
            count: e.click_count,
        });
        cx.notify()
    }
    fn finish_address_click(&mut self, e: &g::MouseUpEvent, w: &Window, cx: &mut Cx) {
        let Some(editor) = self.edits.get(&Field::Address) else { return };
        if !editor.update(cx, |i, _| i.finish_address_click(e, w))
            || !self.stack.is_empty()
            || self.surfaces.overlay()
            || !self.hit(self.mouse).is_some_and(|h| h.action == Intent::Focus(Field::Address))
        {
            return;
        }
        // Only copy a displayed, committed web URL. Never export a search
        // draft, credentials, local path, internal page or another tab's URL.
        let Some((id, url)) = &self.addr else { return };
        let current = {
            let core = self.shared.borrow();
            self.context_tab(&core.b).is_some_and(|t| {
                t.id == *id && t.url == *url && allow_address_autocopy(url, core.b.private(*id))
            })
        };
        if !current || editor.read(cx).value() != url {
            return;
        }
        #[cfg(feature = "qa")]
        {
            // Record only delivery count and length. Never access a shared
            // desktop clipboard in diagnostic builds.
            self.address_copies.0 += 1;
            self.address_copies.1 = url.encode_utf16().count();
            cx.notify();
        }
        #[cfg(not(feature = "qa"))]
        if crate::shell::can_copy_address(w) {
            cx.write_to_clipboard(g::ClipboardItem::new_string(url.clone()));
        }
    }

    pub fn up(&mut self, e: &g::MouseUpEvent, w: &mut Window, cx: &mut Cx) {
        self.mouse = xy(e.position);
        self.mods = e.modifiers;
        if e.button == MouseButton::Left {
            self.finish_address_click(e, w, cx);
        }
        if e.button == MouseButton::Left
            && self.stack.is_empty()
            && !self.studio_open()
            && !self.surfaces.overlay()
            && !self
                .pressed
                .as_ref()
                .is_some_and(|p| p.drag || p.hit.action == Intent::ToggleHome)
        {
            self.home.pointer(self.mouse, true);
        }
        if self.passage_drag(false, cx) {
            self.pressed = None;
            cx.stop_propagation();
            return;
        }
        if self.studio_up(cx) {
            self.pressed = None;
            cx.stop_propagation();
            return;
        }
        let Some(press) = self.pressed.take() else {
            return;
        };
        cx.notify();
        if press.button != e.button {
            self.surfaces.drag = None;
            return;
        }
        if e.button == MouseButton::Right && self.surfaces.right_scrolled {
            self.surfaces.right_scrolled = false;
            return;
        }
        let at = self.hit(self.mouse);
        let from = press.hit.action;
        if press.drag {
            if from == Intent::Float {
                self.run(Intent::Float, press.hit.r, press.hit.depth, w, cx)
            } else if let Err(e) = self.drag_end(from, at, press.hit.r, w, cx) {
                self.say(e)
            }
            self.mods = g::Modifiers::default();
            return;
        }
        if at.as_ref().is_none_or(|h| {
            h.action != from
                || h.spot != press.hit.spot
                || matches!(from, Intent::Quick(..) | Intent::Group(_))
                    && press.hit.label != h.label
        }) {
            return;
        }
        let mut r = press.hit.r;
        let d = press.hit.depth;
        let action = match e.button {
            MouseButton::Right => {
                r = rect(self.mouse.0, self.mouse.1, 1., 1.);
                match from {
                    Intent::Space(id) => Intent::Show(Sheet::Space(id)),
                    Intent::Choose(id) | Intent::Close(id) => {
                        if self.shared.borrow().b.prefs.hands.right_close
                            && !self.mods.shift
                            && d == 0
                            && self.chrome.tab_box.contains(self.mouse.0, self.mouse.1)
                        {
                            Intent::Close(id)
                        } else {
                            Intent::Show(Sheet::Tab(id))
                        }
                    }
                    Intent::Quick(i, j) => Intent::Show(Sheet::Link(i, j)),
                    Intent::Tool(t) => Intent::Show(Sheet::MenuItem(t)),
                    Intent::Bookmark(i) => Intent::Show(Sheet::Record(i)),
                    Intent::Group(i) => Intent::Show(Sheet::Category(i)),
                    _ => return,
                }
            }
            MouseButton::Middle => match from {
                Intent::Choose(id) => Intent::Close(id),
                Intent::Quick(..) | Intent::Bookmark(_) => {
                    self.mods.control = true;
                    from
                }
                _ => return,
            },
            MouseButton::Left => {
                if let Intent::Choose(id) = from {
                    let b = self.shared.borrow();
                    if e.modifiers.control {
                        Intent::Tab(id, TabAction::Select)
                    } else if e.modifiers.shift {
                        Intent::SpaceOp(Op::Group(crate::spaces::GroupOp::ShiftRange(id)))
                    } else if press.count == 2
                        && b.b.prefs.double_close
                        && self.chrome.tab_box.contains(self.mouse.0, self.mouse.1)
                    {
                        Intent::Close(id)
                    } else {
                        from
                    }
                } else {
                    from
                }
            }
            _ => return,
        };
        self.mouse_dispatch = true;
        self.run(action, r, d, w, cx);
        self.mouse_dispatch = false;
        self.mods = g::Modifiers::default()
    }
    pub fn motion(&mut self, e: &g::MouseMoveEvent, _w: &mut Window, cx: &mut Cx) {
        let point = xy(e.position);
        if point != self.mouse
            && self.stack.is_empty()
            && !self.studio_open()
            && !self.surfaces.overlay()
        {
            self.home.pointer(point, false);
        }
        self.mouse = point;
        if self.passage_drag(e.pressed_button == Some(MouseButton::Left), cx) {
            return;
        }
        if self.studio_move(e.pressed_button == Some(MouseButton::Left), cx) {
            return;
        }
        let next = self.hit(self.mouse).map(|h| h.mark());
        if self.hover != next {
            self.hover = next;
            self.hovered = Instant::now();
            cx.notify()
        }
        if self.chrome.hot_edge > 0. || self.chrome.web_full {
            let (x, y) = self.mouse;
            let at_side = self.chrome.rail_edge.is_some_and(|left| {
                if left {
                    x < 3.
                } else {
                    x >= self.grid.screen.w - 3.
                }
            });
            if y < self.chrome.hot_edge.max(3.) || at_side {
                self.chrome.edge_hide_since = None;
                if !self.chrome.top {
                    self.chrome.top = true;
                    cx.notify()
                }
            }
        }
        if let Some(press) = &mut self.pressed {
            if e.pressed_button != Some(press.button) {
                self.pressed = None;
                self.surfaces.drag = None;
                self.surfaces.right_scrolled = false;
                cx.notify();
                return;
            }
            let dragged = (self.mouse.0 - press.pos.0).hypot(self.mouse.1 - press.pos.1) > 6.;
            if press.button != MouseButton::Left {
                if dragged {
                    self.surfaces.right_scrolled = true
                }
                return;
            }
            let was = press.drag;
            if dragged {
                press.drag = matches!(
                    press.hit.action,
                    Intent::Float
                        | Intent::SpaceOp(Op::Handle)
                        | Intent::Space(_)
                        | Intent::Choose(_)
                        | Intent::Quick(..)
                        | Intent::Group(_)
                        | Intent::Gap(_)
                        | Intent::ResizeDock
                )
            }
            if !press.drag {
                if dragged && matches!(press.hit.action, Intent::Transfer(_)) {
                    let action = press.hit.action.clone();
                    if self.transfer_drag_begin(&action, _w, cx) {
                        self.pressed = None;
                        cx.notify()
                    }
                }
                return;
            }
            let hit = press.hit.clone();
            if !was {
                self.begin_drag(&hit)
            }
            self.drag_move(&hit.action);
            cx.notify()
        }
    }
    pub fn wheel(&mut self, e: &g::ScrollEvent, w: &mut Window, cx: &mut Cx) {
        let (x, y) = xy(e.position);
        let (dx, dy) = match e.delta {
            g::ScrollDelta::Pixels(p) => xy(p),
            g::ScrollDelta::Lines(p) => (p.x * 30., p.y * 30.),
        };
        let dy = if dy.abs() < dx.abs() { dx } else { dy };
        if dy == 0. {
            return;
        }
        if let Some(Intent::Focus(f)) = self.hit((x, y)).map(|h| h.action)
            && f.multiline()
            && let Some(edit) = self.edits.get(&f).cloned()
            && edit.update(cx, |v, cx| v.scroll_content(dy, cx))
        {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.studio_wheel((x, y), dy, e.modifiers.control, e.modifiers.shift) {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if (self.search_active() || self.finder.inline_field().is_some())
            && self.finder_scroll((x, y), dy)
        {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let held = self
            .pressed
            .as_ref()
            .is_some_and(|p| p.button == MouseButton::Right);
        if held && std::mem::replace(&mut self.surfaces.right_scrolled, true) {
            cx.stop_propagation();
            return;
        }
        let shared = self.shared.clone();
        let flip = {
            let c = shared.borrow();
            let h = &c.b.prefs.hands;
            self.stack.is_empty()
                && self.chrome.tab_box.contains(x, y)
                && if held { h.right_wheel } else { h.wheel_tabs }
        };
        if flip {
            let action = {
                let c = shared.borrow();
                let current = c.b.current(self.ws).map_or(0, |t| t.id);
                self.cycle_tabs(&c, current, dy > 0., false)
            };
            self.run(action, self.fallback(), 0, w, cx);
            cx.stop_propagation();
            return;
        }
        if held {
            cx.stop_propagation();
            return;
        }
        let turn = |n: usize| {
            if dy < 0. {
                n.saturating_add(1)
            } else {
                n.saturating_sub(1)
            }
        };
        if let Some(layer) = self.stack.last_mut() {
            if layer.bounds.contains(x, y) {
                layer.scroll_by(dy)
            }
        } else if let Some((_, layer)) = &mut self.dock
            && layer.bounds.contains(x, y)
        {
            layer.scroll_by(dy)
        } else if self.chrome.space_box.contains(x, y) {
            if self.pressed.is_none()
                && let Some(next) = self.chrome.space_gesture.step(
                    dy,
                    matches!(e.delta, g::ScrollDelta::Pixels(_)),
                    Instant::now(),
                )
            {
                let target = {
                    let c = self.shared.borrow();
                    let all =
                        c.b.workspaces
                            .iter()
                            .filter(|s| s.window == self.id)
                            .map(|s| s.id)
                            .collect::<Vec<_>>();
                    all.iter()
                        .position(|&id| id == self.ws)
                        .filter(|_| all.len() > 1)
                        .map(|i| {
                            all[if next {
                                (i + 1) % all.len()
                            } else {
                                (i + all.len() - 1) % all.len()
                            }]
                        })
                };
                if let Some(id) = target {
                    self.run(Intent::Space(id), self.chrome.space_box, 0, w, cx);
                }
            }
        } else if self.chrome.tab_box.contains(x, y) {
            self.chrome.tab_offset = turn(self.chrome.tab_offset)
        } else if self.grid.bookmarks.contains(x, y) {
            self.chrome.mark_offset = turn(self.chrome.mark_offset)
        } else if self.home.scroll_view.contains(x, y) {
            self.home.scroll = (self.home.scroll - dy).clamp(0., self.home.max_scroll)
        }
        cx.stop_propagation();
        cx.notify()
    }
    pub fn key(&mut self, e: &g::KeyDownEvent, w: &mut Window, cx: &mut Cx) {
        if e.prefer_character_input {
            return;
        }
        #[cfg(feature = "qa")]
        if self.frames.inject(&e.keystroke.key) {
            cx.notify();
            cx.stop_propagation();
            return;
        }
        #[cfg(feature = "qa")]
        if matches!(
            e.keystroke.key.as_str(),
            "f13" | "f14" | "f15" | "f16" | "f17" | "f18" | "f19" | "f20"
        ) && std::env::args().any(|v| v == "--qa-clauses")
            && std::env::args().any(|v| v == "--qa-ime")
            && let Some(f) = self.focused(w, cx)
            && matches!(
                f,
                Field::Address
                    | Field::Home
                    | Field::Search
                    | Field::Name
                    | Field::Question
                    | Field::Find
                    | Field::Memo(..)
            )
            && let Some(edit) = self.edits.get(&f).cloned()
        {
            let key = e.keystroke.key.as_str();
            if key == "f20" {
                if edit.read(cx).composing() {
                    self.keyboard_action("w", true, false, false, false, w, cx);
                }
            } else {
                edit.update(cx, |t, cx| t.fixture(key, w, cx))
            }
            cx.stop_propagation();
            return;
        }
        if self
            .focused(w, cx)
            .is_some_and(|f| self.edits.get(&f).is_some_and(|e| e.read(cx).composing()))
        {
            return;
        }
        let k = &e.keystroke;
        if self.keyboard_action(
            &k.key,
            k.modifiers.control,
            k.modifiers.shift,
            k.modifiers.alt,
            e.is_held,
            w,
            cx,
        ) {
            cx.stop_propagation()
        }
    }
    pub fn keyboard_action(
        &mut self,
        key: &str,
        ctrl: bool,
        shift: bool,
        alt: bool,
        repeat: bool,
        w: &mut Window,
        cx: &mut Cx,
    ) -> bool {
        let field = self.focused(w, cx);
        self.mods = g::Modifiers {
            control: ctrl,
            shift,
            alt,
            ..Default::default()
        };
        if self.map_only() && key != "escape" {
            self.leave_map()
        }
        if !self.shared.borrow().life.interactive() {
            return true;
        }
        if key == "escape" && !ctrl && !shift && !alt && self.pressed.take().is_some() {
            self.surfaces.drag = None;
            self.surfaces.right_scrolled = false;
            cx.notify();
            return true;
        }
        if let Some(f) = field
            && let Some(edit) = self.edits.get(&f).cloned()
        {
            if edit.read(cx).composing() {
                return false;
            }
            if edit.update(cx, |i, cx| i.nav_key(key, shift, ctrl, alt, w, cx)) {
                return true;
            }
            if ctrl
                && !alt
                && (key == "enter" && f.multiline()
                    || key == "s"
                        && matches!(
                            f,
                            Field::Memo(..)
                                | Field::NoteEdit(..)
                                | Field::Detached(..)
                                | Field::CompareMemo(..)
                        ))
            {
                if !repeat {
                    let d = if !self.stack.is_empty() {
                        2
                    } else if self.using_dock {
                        1
                    } else {
                        0
                    };
                    self.run(Intent::Submit(f), self.anchor(&Intent::Focus(f)), d, w, cx)
                }
                return true;
            }
        }
        if field.is_none() && self.passage_key(key, ctrl, shift, alt, cx) {
            return true;
        }
        if self.panel_key(key, ctrl, shift, alt, w, cx) {
            return true;
        }
        if self.studio_key(key, ctrl, shift, alt, repeat, w, cx) {
            return true;
        }
        if self.search_key(key, ctrl, shift, alt, repeat, w, cx) {
            return true;
        }
        if field == Some(Field::Chord) && key != "escape" && key != "enter" {
            return self.resolve_keys(key, ctrl, shift, alt, repeat, w, cx);
        }
        if self.lens_key(key, ctrl, alt, shift, w, cx) {
            return true;
        }
        if key == "escape" && !ctrl && !alt && !shift {
            if !self.stack.is_empty() {
                self.dismiss(false, w, cx)
            } else if field.is_some() {
                self.addr = None;
                self.for_shell(w, cx);
                cx.notify()
            } else if self.home.editing {
                self.home.editing = false;
                cx.notify()
            } else if self.home.focus {
                self.home.focus = false;
                cx.notify()
            } else if self.chrome.full || self.chrome.web_full {
                self.run(Intent::Full, self.fallback(), 0, w, cx)
            } else if self.dock.is_some() {
                self.using_dock = true;
                self.dismiss(false, w, cx)
            } else if self
                .context_tab(&self.shared.borrow().b)
                .is_some_and(|v| v.act.loading)
            {
                return self.resolve_keys(key, ctrl, shift, alt, repeat, w, cx);
            } else {
                return false;
            }
            return true;
        }
        if (key == "enter" || key == "space" && field.is_none()) && !ctrl && !alt {
            if repeat {
                return true;
            }
            if let Some(f) = field {
                let r = self.anchor(&Intent::Focus(f));
                let d = if !self.stack.is_empty() {
                    2
                } else if self.using_dock {
                    1
                } else {
                    0
                };
                self.run(Intent::Submit(f), r, d, w, cx);
                return true;
            }
            if let Some(k) = &self.keyboard
                && let Some(h) = self.hits.iter().find(|h| h.is_marked(k))
            {
                self.run(h.action.clone(), h.r, h.depth, w, cx);
                return true;
            }
        }
        if !ctrl
            && !alt
            && matches!(key, "pageup" | "pagedown" | "home" | "end")
            && (field.is_none() || !matches!(key, "home" | "end"))
            && let Some(layer) = self.stack.last_mut().or_else(|| {
                self.dock
                    .as_mut()
                    .filter(|_| self.using_dock)
                    .map(|v| &mut v.1)
            })
        {
            match key {
                "home" => layer.scroll = 0.,
                "end" => layer.scroll = layer.cap,
                "pageup" => layer.scroll_by((layer.bounds.h - 95.).max(36.)),
                _ => layer.scroll_by(-(layer.bounds.h - 95.).max(36.)),
            }
            self.keyboard = None;
            self.for_shell(w, cx);
            cx.notify();
            return true;
        }
        if (!ctrl
            && !alt
            && (key == "tab"
                || matches!(key, "up" | "down") && (!self.stack.is_empty() || self.using_dock)))
            || key == "f6" && (!self.stack.is_empty() || self.using_dock)
        {
            let d = if !self.stack.is_empty() {
                2
            } else if self.using_dock {
                1
            } else {
                0
            };
            let legal = self
                .hits
                .iter()
                .filter(|h| {
                    h.depth == d
                        && h.r.visible()
                        && !matches!(
                            h.action,
                            Intent::None
                                | Intent::Move
                                | Intent::Gap(_)
                                | Intent::ResizeDock
                                | Intent::Paragraph(_)
                        )
                })
                .cloned()
                .collect::<Vec<_>>();
            if !legal.is_empty() {
                let from = legal.iter().position(|h| {
                    field.map_or_else(
                        || self.keyboard.as_ref().is_some_and(|m| h.is_marked(m)),
                        |f| h.action == Intent::Focus(f),
                    )
                });
                let before = shift || key == "up";
                let n = legal.len();
                let i = from
                    .map(|i| if before { (i + n - 1) % n } else { (i + 1) % n })
                    .unwrap_or(if before { n - 1 } else { 0 });
                let h = &legal[i];
                if let Intent::Focus(f) = h.action {
                    self.focus_field(f, true, w, cx)
                } else {
                    self.for_shell(w, cx);
                    self.keyboard = Some(h.mark());
                    cx.notify()
                }
                return true;
            }
        }
        if self.portal.active {
            return false;
        }
        if self.stack.last().is_some_and(|l| l.what.modal()) {
            return false;
        }
        let handled = self.resolve_keys(key, ctrl, shift, alt, repeat, w, cx);
        self.mods = g::Modifiers::default();
        handled
    }

    pub fn on_idle(&mut self, w: &mut Window, cx: &mut Cx) {
        if !self.shared.borrow().life.interactive() {
            return;
        }
        self.memo_idle(cx);
        self.passage_idle(w, cx);
        self.design_idle(w, cx);
        self.screen_idle(w, cx);
        if self.pinned_image() {
            return;
        }
        self.search_idle(w, cx);
        if self.finder.window {
            if self.finder.sent.is_some_and(|v| v.elapsed().as_secs() > 3) {
                self.finder.sent = None;
                self.finder.error = "未收到打开回执，请检查原窗口。未自动重试。".into();
                cx.notify()
            }
            return;
        }
        if let Err(e) = self.external_next(w, cx) {
            self.say(e)
        }
        self.center_idle(w, cx);
        if self.chrome.top
            && self.stack.is_empty()
            && self.pressed.is_none()
            && self.keyboard.is_none()
        {
            // The page is a child HWND. It receives the move out of the overlay,
            // so GPUI alone cannot determine when it is safe to retract.
            use windows_sys::Win32::{
                Foundation::POINT, Graphics::Gdi::ScreenToClient,
                UI::WindowsAndMessaging::GetCursorPos,
            };
            let mut point = POINT::default();
            let window = crate::shell::hwnd(w);
            if window != 0
                && unsafe {
                    GetCursorPos(&mut point) != 0 && ScreenToClient(window as _, &mut point) != 0
                }
            {
                let scale = w.scale_factor().max(0.1);
                let x = point.x as f32 / scale;
                let y = point.y as f32 / scale;
                let keep = self.grid.screen.contains(x, y)
                    && (y <= self.grid.bookmarks.bottom() + 5. || self.grid.rail.contains(x, y));
                if keep {
                    self.chrome.edge_hide_since = None
                } else if self
                    .chrome
                    .edge_hide_since
                    .get_or_insert_with(Instant::now)
                    .elapsed()
                    .as_millis()
                    >= 230
                {
                    self.chrome.top = false;
                    self.chrome.edge_hide_since = None;
                    cx.notify()
                }
            }
        }
        self.hover_map(w, cx);
        self.query_idle(w, cx)
    }
    pub fn query_idle(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.using_dock || !self.stack.is_empty() {
            if self.ui_dirty {
                return;
            }
            let field = self.focused(w, cx);
            if let Some(Field::Query | Field::Find) = field {
                let q = self.text(field.unwrap(), cx);
                if q != self.draft.query {
                    self.draft.recent_use = Some(Instant::now());
                    self.draft.query = q;
                }
                if self
                    .draft
                    .recent_use
                    .is_some_and(|t| t.elapsed() > Duration::from_millis(135))
                {
                    self.draft.recent_use = None;
                    let f = field.unwrap();
                    if f == Field::Find {
                        self.draft.results = None;
                        self.run(Intent::Find(true), self.anchor(&Intent::Focus(f)), 2, w, cx)
                    } else {
                        let shared = self.shared.clone();
                        let c = shared.borrow();
                        if let Some(l) = self.pop().cloned()
                            && let Err(e) = self.search_rows(&c, &l)
                        {
                            self.say(e)
                        }
                    }
                    cx.notify()
                }
            }
        }
    }
    pub fn on_notice(&mut self, n: Notice, w: &mut Window, cx: &mut Cx) -> Fallible {
        let shared = self.shared.clone();
        match n {
            Notice::Session(signal) => return self.session_signal(signal, w, cx),
            Notice::ChildLens(parent, child) => {
                self.child_lens(&mut shared.borrow_mut(), parent, child, w, cx)?;
            }
            Notice::RecallLittle => {
                if self.surfaces.little()
                    && !self.surfaces.closing
                    && self.stack.is_empty()
                    && self
                        .context_tab(&shared.borrow().b)
                        .is_some_and(|t| t.url == crate::navigation::HOME)
                {
                    if !cfg!(feature = "qa")
                        && crate::shortcuts::Origin::current()
                            .is_some_and(|o| o.pid == std::process::id())
                    {
                        w.activate_window()
                    }
                    self.focus_field(Field::Lens, false, w, cx);
                }
            }
            Notice::ResearchKey(seed) => self.mount_search(seed, w, cx),
            Notice::SearchSubmit(job) => self.accept_search(*job, w, cx),
            Notice::SearchApplied(token, result) => self.search_applied(token, result, w, cx)?,
            Notice::Hotkey(signal) => self.registered_key(signal, w, cx)?,
            Notice::Message(m) => self.say(m),
            Notice::Removed(s, ids) => {
                if self.visible_layer().is_some_and(|l|{
                    use crate::library::View::*;
                    l.target.workspace==s.workspace&&l.target.environment==s.environment&&
                        matches!(l.what,Sheet::Record(id)|Sheet::Study(Edit(id)|Markdown(id,_)|Share(id)|Recent(id)|Remove(id))
                            |Sheet::Notes(crate::notebook::View::Edit(Field::NoteEdit(_,id))) if ids.contains(&id))
                }){
                    self.for_shell(w,cx);self.pending_focus=None;self.keyboard=None;
                    self.edits.remove(&Field::Transfer(25));
                }
                self.screen_revoked(s, &ids, w, cx);
                self.finder.forget(s, Some(&ids));
                self.transfer_forget(s);
                for &id in ids.iter() {
                    self.books.forget(s, id);
                    self.detach_note(s, id, w, cx);
                }
                self.draft
                    .rows
                    .retain(|r| r.scope != s || !ids.contains(&r.id));
                if self.pop().is_some_and(|l|l.target.workspace==s.workspace&&l.target.environment==s.environment
                    &&matches!(l.what,Sheet::Study(crate::library::View::Share(id)) if ids.contains(&id))){
                    self.edits.remove(&Field::Quote);
                }
            }
            Notice::RevokePreview => self.books.revoke_preview(),
            Notice::Exclusion(s, host) => {
                self.books.revoke_preview();
                let c = shared.borrow();
                self.screen_exclusion(&c, s, &host);
                self.finder.clear_source(s, &host);
                self.draft.rows.retain(|r| {
                    r.scope != s || !host.is_empty() && navigation::host(&r.url) != host
                });
            }
            Notice::HistoryCleared(s) => {
                if self.visible_layer().is_some_and(|l| {
                    l.target.workspace == s.workspace
                        && l.target.environment == s.environment
                        && matches!(l.what, Sheet::Study(crate::library::View::Markdown(..)))
                }) {
                    self.for_shell(w, cx);
                    self.pending_focus = None;
                    self.keyboard = None;
                }
                self.finder.forget(s, None);
                self.transfer_forget(s);
                self.books.forget_history(s);
                self.draft
                    .rows
                    .retain(|r| r.scope != s || r.kind != Kind::History);
            }
            Notice::Configured(receipt) => self.preference_reply(receipt, w, cx),
            Notice::Stored(version, saved) => {
                if self.exit_saved(&mut shared.borrow_mut(), version, saved, w)? {
                    shared.borrow_mut().hosts.cache.release(true, cx);
                    return Ok(());
                }
                self.design_response(&mut shared.borrow_mut(), version);
                if self.parking.as_ref().is_none_or(|p| p.version != version) {
                    return Ok(());
                }
                let pending = self.parking.take().unwrap();
                let mut c = shared.borrow_mut();
                if !saved {
                    c.b.sessions.retain(|s| s.id != pending.session);
                    c.changed();
                    return Err("保存失败，保留了所有页面与原来的出发点，可重试".into());
                }
                self.draft.last_snapshot = Some(pending.session);
                self.checkpoints.remove(&pending.trail.root.workspace);
                let pages = c.b.ready_to_park(&pending, self.ws)?;
                self.return_origin(&mut c, &pending.trail)?;
                let mut count = 0;
                for id in pages {
                    if !c.lab_holds(id) && c.park_page(id).is_ok() {
                        count += 1
                    }
                }
                let kept = pending
                    .pages
                    .iter()
                    .filter(|(t, _, _)| !c.discarding(t.tab))
                    .filter_map(|(target, _, _)| c.b.tab(target.tab))
                    .map(|t| t.display().chars().take(30).collect::<String>())
                    .collect::<Vec<_>>();
                self.say(if kept.is_empty() {
                    format!("现场已保存，正在核对 {count} 页")
                } else {
                    format!("现场已保存，仍保留 {}", kept.join("、"))
                });
            }
            Notice::Parked(ok) => {
                if !ok {
                    self.close_ok = false;
                    self.surfaces.closing = false;
                    return Err("网页尚未完成移交，已保留窗口，请稍后重试".into());
                }
                if self.surfaces.little()
                    && let Some(origin) = shared.borrow_mut().hosts.return_to.remove(&self.id)
                {
                    origin.restore(crate::shell::hwnd(w))
                }
                self.retire_surface(w, cx);
                return Ok(());
            }
            Notice::Closed(id, recovery) => {
                let mut draft = self.nav_memory.remove(&id);
                if let Some((key, last)) = &self.addr
                    && *key == id
                {
                    let value = self.text(Field::Address, cx);
                    if value != *last {
                        draft = Some(value)
                    }
                    self.addr = None;
                }
                if let (Some(s), Some(text)) = (recovery, draft) {
                    self.finder.rescue(s, text)
                }
                self.lens_closed(&mut shared.borrow_mut(), id, w, cx);
                if self.surfaces.comparison.is_some_and(|l| l.tab == id) {
                    self.surfaces.comparison = None
                }
                self.pending_scroll.remove(&id);
                self.checkpoints.retain(|_, t| t.root.tab != id);
                self.stack.retain(|l| {
                    l.target.tab != id
                        || matches!(
                            l.what,
                            Sheet::Tool(Tool::Downloads | Tool::Tasks | Tool::Ai | Tool::Library)
                        )
                });
                if self.web_focus {
                    self.for_shell(w, cx)
                }
            }
            Notice::Switch(ws) => {
                let mut c = shared.borrow_mut();
                if !c.b.space(ws).is_some_and(|s| s.window == self.id) {
                    return Ok(());
                }
                self.ws = ws;
                c.b.switch(ws)?;
                self.stack.clear();
                self.web_focus = false;
                c.changed();
                if !cfg!(feature = "qa") {
                    w.activate_window()
                }
            }
            Notice::Recovery => {
                let r = self.anchor(&Intent::Tool(Tool::Import));
                self.show(
                    &mut shared.borrow_mut(),
                    Sheet::Tool(Tool::Import),
                    Intent::Tool(Tool::Import),
                    r,
                    0,
                    w,
                    cx,
                )?;
                self.say("独立恢复资料 · 仅在此副本导入，原目录未接管");
            }
            Notice::External(item) => {
                shared.borrow_mut().restore_tray(true)?;
                if !self.surfaces.form.main() {
                    let mut c = shared.borrow_mut();
                    let win = c.first_window();
                    c.notify(win, Notice::External(item));
                    return Ok(());
                }
                if self.surfaces.external.len() >= 16 {
                    return Err("待处理的外部请求已满，请稍后再试".into());
                }
                self.surfaces.external.push_back(item);
                if !cfg!(feature = "qa") {
                    w.activate_window()
                }
                self.external_next(w, cx)?
            }
            Notice::Relaunch => {
                shared.borrow_mut().restore_tray(true)?;
                if !cfg!(feature = "qa") {
                    w.activate_window()
                }
            }
            Notice::Browser(event) => {
                let reads_page = crate::runtime::protection::needs_access(&event.kind);
                if !shared.borrow().life.interactive()
                    && (reads_page || matches!(event.kind.as_str(), "focus" | "shortcut"))
                {
                    return Ok(());
                }
                if reads_page
                    && shared
                        .borrow()
                        .b
                        .tab(event.tab)
                        .is_none_or(|t| t.act.restricted)
                {
                    return Ok(());
                }
                let id = event.tab;
                let v = &event.data;
                let (source, active) = {
                    let c = shared.borrow();
                    let source =
                        c.b.tab(id)
                            .filter(|t| {
                                t.environment == event.env
                                    && t.act.doc == event.doc
                                    && t.live()
                                    && c.site_visible(id)
                                    && c.window_for(id) == self.id
                                    && (self.lens_focus(id)
                                        || !self.surfaces.little()
                                            && c.b.space(self.ws).is_some_and(|s| {
                                                s.active == id || s.split.contains(&id)
                                            }))
                            })
                            .map(Tab::target);
                    (
                        source,
                        source.is_some() && self.context_tab(&c.b).is_some_and(|t| t.id == id),
                    )
                };
                match event.kind.as_str() {
                    "focus" => {
                        if self.map_only() {
                            self.leave_map()
                        }
                        if source.is_none() || !self.stack.is_empty() {
                            return Ok(());
                        }
                        // CEF focus events are asynchronous. The host may have
                        // regained focus or lost it to a different window by now.
                        if let Some(field) = self.focused(w, cx) {
                            let older = v.get("input_tick").is_some_and(|tick| {
                                self.edits[&field].read(cx).supersedes_page_click(number(tick) as u32)
                            });
                            if older {
                                // A delayed native child can acquire the OS
                                // keyboard after the editor has its caret.
                                if crate::shell::child_has_focus(w) {
                                    self.take_keyboard(w);
                                }
                                return Ok(());
                            }
                            if !crate::shell::child_has_focus(w) {
                                return Ok(());
                            }
                        }
                        let mut c = shared.borrow_mut();
                        self.focus_origin(&mut c, id)?;
                        self.web_focus = true;
                        self.keyboard = None;
                        w.focus(&self.focus, cx)
                    }
                    "shortcut" => {
                        if active {
                            self.keyboard_action(
                                &string(&v["key"]),
                                flag(&v["ctrl"]),
                                flag(&v["shift"]),
                                flag(&v["alt"]),
                                flag(&v["repeat"]),
                                w,
                                cx,
                            );
                        }
                    }
                    "found"
                        if active
                            && self.pop().is_some_and(|l| {
                                l.what == Sheet::Tool(Tool::Find) && Some(l.target) == source
                            }) =>
                    {
                        self.draft.results = Some((number(&v["active"]), number(&v["count"])))
                    }
                    "fullscreen" if active && self.stack.is_empty() => {
                        if self.chrome.web_full != flag(&v["enabled"]) {
                            self.chrome.web_full = flag(&v["enabled"]);
                            self.chrome.top = false;
                            w.toggle_fullscreen()
                        }
                    }
                    "takeover" => self.say("已取回控制，后续旧授权操作已停止"),
                    "permission" => {
                        if active && w.is_window_active() && self.stack.is_empty() {
                            self.feedback = Some(format!(
                                "{}  ·  {}",
                                string(&v["origin"]),
                                crate::site::permission_label(v)
                            ));
                            let a = self.anchor(&Intent::Show(Sheet::Identity(id)));
                            self.run(
                                Intent::Show(Sheet::Permission(id, event.request)),
                                a,
                                0,
                                w,
                                cx,
                            )
                        } else {
                            shared.borrow().host.send(Command::Permission {
                                tab: id,
                                doc: event.doc,
                                request: event.request,
                                allow: false,
                            })?
                        }
                    }
                    "document" => {
                        if self
                            .last_read
                            .is_some_and(|t| t.tab == id && t.document != event.doc)
                        {
                            self.last_read = None;
                            self.books.capture = None
                        }
                        if active {
                            self.draft.results = None;
                        }
                    }
                    "loaded" => {
                        let mut c = shared.borrow_mut();
                        if let Some(t) = c.b.tab_mut(id).filter(|t| t.act.doc == event.doc) {
                            let restore = t
                                .act
                                .resume_scroll
                                .take()
                                .map(|(url, y)| (url, String::new(), y));
                            if let Some((url, text, scroll)) =
                                self.pending_scroll.remove(&id).or(restore)
                            {
                                if url != t.url || number(&v["status"]) >= 400 {
                                    return Err("来源已变化或暂时离线，保留本地选段".into());
                                }
                                let target = t.target();
                                let purpose = if text.is_empty() {
                                    Purpose::ResumeScroll
                                } else {
                                    Purpose::Locate
                                };
                                c.page(
                                    self.id,
                                    target,
                                    PageAction::Locate { text, scroll },
                                    purpose,
                                    0,
                                )?;
                            }
                        }
                    }
                    "context" if self.stack.is_empty() && source.is_some() => {
                        let item = number(&v["action"]);
                        let mut c = shared.borrow_mut();
                        if item > 9 || !c.b.prefs.context_menu.contains(&(item as u8)) {
                            return Ok(());
                        }
                        if c.b.private(id) && matches!(item, 6 | 8 | 9) {
                            return Ok(());
                        }
                        if !active {
                            self.focus_origin(&mut c, id)?
                        }
                        let a = self
                            .surfaces
                            .positions
                            .get(&id)
                            .copied()
                            .ok_or("网页已离开原位置")?;
                        let at = rect(
                            (a.x + number(&v["x"]) as f32).min(a.right()),
                            (a.y + number(&v["y"]) as f32).min(a.bottom()),
                            2.,
                            2.,
                        );
                        let next = match item {
                            5 => Intent::SpaceOp(Op::Clipboard(1)),
                            6 => Intent::Tool(Tool::Note),
                            7 => Intent::Tool(Tool::Read),
                            8 => Intent::Tool(Tool::Ai),
                            9 => Intent::Tool(Tool::Star),
                            _ => return Ok(()),
                        };
                        if let Intent::Tool(tool) = next {
                            self.show(&mut c, Sheet::Tool(tool), Intent::None, at, 0, w, cx)?
                        } else {
                            self.execute(&mut c, next, at, 0, w, cx)?
                        }
                    }
                    "translate" if self.stack.is_empty() && source.is_some() => {
                        let mut c = shared.borrow_mut();
                        if !active {
                            self.focus_origin(&mut c, id)?
                        }
                        let a = self
                            .surfaces
                            .positions
                            .get(&id)
                            .copied()
                            .unwrap_or(self.grid.page);
                        let at = rect(
                            a.x + number(&v["x"]) as f32,
                            a.y + number(&v["y"]) as f32,
                            2.,
                            2.,
                        );
                        self.show(
                            &mut c,
                            Sheet::Tool(Tool::Translate),
                            Intent::None,
                            at,
                            0,
                            w,
                            cx,
                        )?
                    }
                    "peek_escape" if active && self.stack.is_empty() && self.lens_focus(id) => {
                        self.close_lens(&mut shared.borrow_mut(), false, w, cx)?
                    }
                    "gesture" | "super_drag" if self.stack.is_empty() && source.is_some() => self
                        .handle_gesture(
                        &mut shared.borrow_mut(),
                        &event,
                        source.unwrap(),
                        w,
                        cx,
                    )?,
                    "permission_done" => {
                        self.stack.retain(|l| {
                            l.target.document != event.doc
                                || l.what != Sheet::Permission(id, event.request)
                        });
                    }
                    "peek" | "little" | "side_page" | "excerpt" if self.stack.is_empty() => {
                        let Some(target) = source else { return Ok(()) };
                        let mut c = shared.borrow_mut();
                        if event.kind == "excerpt" {
                            if c.b.private(id) {
                                return Err("无痕页不会保存摘录".into());
                            }
                            c.page(self.id, target, PageAction::Capture, Purpose::Excerpt, 0)?;
                        } else {
                            let url = navigation::checked_web(&string(&v["url"]))?;
                            let a = self
                                .surfaces
                                .positions
                                .get(&id)
                                .copied()
                                .unwrap_or(self.grid.page);
                            let anchor = rect(
                                a.x + number(&v["x"]) as f32,
                                a.y + number(&v["y"]) as f32,
                                2.,
                                2.,
                            );
                            let way = match event.kind.as_str() {
                                "little" => Way::Little,
                                "side_page" => Way::Web,
                                _ => Way::Peek,
                            };
                            self.begin_reading(&mut c, target, &url, way, anchor, w, cx)?;
                        }
                    }
                    _ => {}
                }
            }
            Notice::Library(res) => {
                if self.notebook.writing(res.op) {
                    return self.memo_response(&mut shared.borrow_mut(), res, w, cx);
                }
                if let Some(done) = self.screen_response(&res) {
                    cx.notify();
                    return done;
                }
                {
                    let mut c = shared.borrow_mut();
                    if self.books.waiting(res.op) {
                        return self.local_response(&mut c, res, w, cx);
                    }
                    if self.lab_storage(&mut c, &res) || self.transfer_storage(&mut c, &res) {
                        return Ok(());
                    }
                }
                let writing = self.books.writing.remove(&res.op);
                let result = match res.result {
                    Ok(r) => r,
                    Err(e) => {
                        self.draft.loading = false;
                        if let Some((f, _)) = writing
                            && self
                                .pop()
                                .is_some_and(|l| crate::library::memo(l.target) == f)
                        {
                            self.focus_field(f, false, w, cx);
                            return Err(format!("保存未完成，草稿保留。{e}"));
                        }
                        return Err(e);
                    }
                };
                match result {
                    Update::Suggest {
                        token,
                        target,
                        rows,
                    } => self.finder.receive(&shared.borrow(), token, target, rows),
                    Update::Rows {
                        scope,
                        token,
                        records,
                        ..
                    } => {
                        if self.draft.token == token
                            && self.pop().is_some_and(|l| {
                                l.target.workspace == scope.workspace
                                    && l.target.environment == scope.environment
                            })
                        {
                            self.draft.rows = records;
                            self.draft.loading = false;
                        }
                    }
                    Update::Committed { record: r, .. } => {
                        if r.kind == Kind::Bookmark {
                            self.say("已加入书签栏")
                        } else if r.kind == Kind::Source {
                            self.say("正文与阅读位置已保存到本机")
                        } else if r.kind == Kind::Excerpt {
                            self.say("摘录已保存，点出处可定位原句")
                        } else if r.kind == Kind::Note {
                            self.say("已保存本地笔记");
                            if let Some((f, text)) = writing
                                && text == r.body
                                && self.text(f, cx) == text
                            {
                                self.set(f, "", w, cx)
                            }
                        }
                        if let Some(l) = self.pop().cloned() {
                            self.search_rows(&shared.borrow(), &l)?
                        }
                    }
                    Update::Removed(..) => {
                        self.say("记录已移除");
                        if let Some(l) = self.pop().cloned() {
                            self.search_rows(&shared.borrow(), &l)?
                        }
                    }
                    Update::Cleared(_, n) => self.say(format!("已清理 {n} 条历史记录")),
                    Update::Preview(_, plan) => {
                        self.draft.import = Some(plan);
                        self.draft.loading = false;
                    }
                    Update::Imported(_, info) => {
                        self.draft.batch = info.batch;
                        self.say("导入完成，保留批次可撤销");
                        self.draft.loading = false;
                    }
                    Update::Undone(_, count) => {
                        self.draft.batch.clear();
                        self.say(format!("已撤销 {} 条导入记录", count.len()))
                    }
                    Update::Completed(s) => self.say(s),
                    _ => {}
                }
            }
            Notice::Done(a, e) => {
                if let Purpose::Screen(full) = a.task {
                    return self.screen_done(a.target, e, full);
                }
                if matches!(a.task, Purpose::SearchSelection) {
                    if self.finder.capture != Some(e.request) {
                        return Ok(());
                    }
                    self.finder.capture = None;
                    if !w.is_window_active() && !cfg!(feature = "qa") {
                        return Ok(());
                    }
                    if e.kind == "error" {
                        return Err(string(&e.data["message"]));
                    }
                    let mut c = shared.borrow_mut();
                    if self.context_tab(&c.b).map(Tab::target) != Some(a.target) {
                        return Err("原页面已移动，已丢弃选区".into());
                    }
                    let text = if e.kind == "capture" {
                        e.data["selection"].as_str().unwrap_or("")
                    } else {
                        ""
                    };
                    return self.start_search(
                        &mut c,
                        crate::search::Seed {
                            target: a.target,
                            initial: text.chars().take(1024).collect(),
                            origin: None,
                        },
                        w,
                        cx,
                    );
                }
                if e.kind == "error" {
                    return Err(string(&e.data["message"]));
                }
                let mut c = shared.borrow_mut();
                let t = c.b.resolve(a.target)?;
                if c.window_for(t.id) != self.id {
                    return Ok(());
                }
                let scope = t.scope();
                match a.task {
                    task @ (Purpose::Excerpt | Purpose::Read) => {
                        let capture = Capture::from_event(scope, t.id, t.act.doc, &e.data)
                            .map_err(|e| e.to_string())?;
                        if matches!(task, Purpose::Excerpt) {
                            let r = capture.excerpt().map_err(|e| e.to_string())?;
                            c.save(self.id, r)?;
                        } else {
                            let live = |l: &Layer| {
                                l.target == a.target && l.what == Sheet::Tool(Tool::Read)
                            };
                            if self.stack.iter().any(live)
                                || self.dock.as_ref().is_some_and(|(_, l)| live(l))
                            {
                                self.last_read = Some(a.target);
                                self.resume_reading(
                                    a.target,
                                    crate::library::read_key(&capture.text),
                                );
                                self.books.capture = Some(capture)
                            }
                        }
                    }
                    Purpose::ResumeScroll | Purpose::SearchSelection => {}
                    Purpose::Locate => self.say(if flag(&e.data["matched"]) {
                        "已定位原句"
                    } else {
                        "未找到原句，已回到原阅读位置"
                    }),
                    Purpose::Screen(_) => unreachable!(),
                    Purpose::Lab(_) | Purpose::Site(_) | Purpose::Agent(_) => {}
                }
            }
        }
        cx.notify();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::allow_address_autocopy;

    #[test]
    fn address_autocopy_respects_privacy_and_login_parameters() {
        let page = "https://example.invalid/find?q=notes#part";
        assert!(allow_address_autocopy(page, false));
        assert!(!allow_address_autocopy(page, true));
        for address in [
            "zhi://newtab",
            "file:///C:/local",
            "https://user:pass@example.invalid/",
            "https://example.invalid/?a=1&%74oken=fixture",
            "https://example.invalid/?X-Amz-Signature=fixture",
            "https://example.invalid/#access_token=fixture",
            "https://example.invalid/#access_token=fixture&next=/home?view=recent",
            "https://example.invalid/#/login?code=fixture",
        ] {
            assert!(!allow_address_autocopy(address, false));
        }
    }
}
