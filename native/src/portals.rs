//! A floating tool is a second GPUI host of the very same Shell. Only local
//! geometry, focus, edits, query and menu navigation move between hosts.
//! Renderer ownership, task IDs and access to the web page never move.
use crate::{
    geometry::{Grid, Rect},
    input::TextInput,
    model::*,
    panel::{Panel, Tone},
    prefs::{Side, Tool},
    runtime::{Core, Notice, Purpose},
    shell::{Cx, Draft, Shell, hwnd},
    spaces::{WindowForm, windows},
    storage::Update,
    ui::*,
};
use gpui::{self as g, AnyWindowHandle, Entity, FocusHandle, Window, prelude::*, px, size};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    mem,
    time::{Duration, Instant},
};
use zhi_data::{Record, Scope};
use zhi_intelligence::Target;
mod host;
mod mode;
#[cfg(test)]
mod tests;
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Presentation {
    #[default]
    Near,
    Held,
    Side,
    Page,
    Child,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Op {
    Hold,
    Merge,
    Top,
    Back,
    Hide,
}
pub fn entry(op: Op) -> Intent {
    Intent::Panel(op)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
    Research,
    Notes,
    Transfer,
}
fn group(t: Tool) -> Option<Group> {
    Some(match t {
        Tool::Ai | Tool::Tasks | Tool::Rules | Tool::Translate => Group::Research,
        Tool::Note | Tool::Library | Tool::Bookmarks | Tool::History | Tool::Read => Group::Notes,
        Tool::Downloads | Tool::Sniff | Tool::Import => Group::Transfer,
        _ => return None,
    })
}
pub fn detachable(s: &Sheet) -> bool {
    matches!(
        s,
        Sheet::Tool(
            Tool::Ai
                | Tool::Note
                | Tool::Tasks
                | Tool::Downloads
                | Tool::Sniff
                | Tool::Translate
                | Tool::Read
                | Tool::Library
                | Tool::History
                | Tool::Bookmarks
        )
    )
}
pub fn manageable(s: &Sheet) -> bool {
    matches!(
        s,
        Sheet::Center(_)
            | Sheet::Keyboard
            | Sheet::Tool(
                Tool::Ai
                    | Tool::Library
                    | Tool::Note
                    | Tool::History
                    | Tool::Bookmarks
                    | Tool::Downloads
                    | Tool::Sniff
                    | Tool::Extensions
                    | Tool::Scripts
                    | Tool::Privacy
                    | Tool::Settings
                    | Tool::Layout
                    | Tool::Performance
                    | Tool::Proxy
                    | Tool::Tasks
                    | Tool::Agent
                    | Tool::Rules
                    | Tool::Import
                    | Tool::Help
                    | Tool::Translate
                    | Tool::Read
                    | Tool::Theme
                    | Tool::Passwords
                    | Tool::Filter
                    | Tool::Media
                    | Tool::Tabs
            )
    )
}
fn moves(g: Group, f: Field) -> bool {
    if f == Field::Query {
        return true;
    }
    match g {
        Group::Research => matches!(
            f,
            Field::Question
                | Field::Model
                | Field::Endpoint
                | Field::Provider
                | Field::Secret
                | Field::Lab(_)
        ),
        Group::Transfer => matches!(f,Field::Transfer(i) if i!=25),
        Group::Notes => matches!(
            f,
            Field::Memo(..)
                | Field::NoteEdit(..)
                | Field::Detached(..)
                | Field::CompareMemo(..)
                | Field::Quote
                | Field::Transfer(25)
        ),
    }
}
#[derive(Default)]
struct Query {
    text: String,
    token: u64,
    rows: Vec<Record>,
    loading: bool,
    recent: Option<Instant>,
}
impl Query {
    fn switch(&mut self, p: &mut Draft) {
        mem::swap(&mut self.text, &mut p.query);
        mem::swap(&mut self.token, &mut p.token);
        mem::swap(&mut self.rows, &mut p.rows);
        mem::swap(&mut self.loading, &mut p.loading);
        mem::swap(&mut self.recent, &mut p.recent_use);
    }
}
type EditMap = HashMap<Field, Entity<TextInput>>;
struct Local {
    pictures: Option<crate::screen::Studio>,
    grid: Grid,
    hits: Vec<Hit>,
    keyboard: Option<ControlMark>,
    hover: Option<ControlMark>,
    mouse: (f32, f32),
    pressed: Option<Press>,
    stack: Vec<Layer>,
    dock: Option<(Side, Layer)>,
    using_dock: bool,
    ws: Id,
    focus: FocusHandle,
    web_focus: bool,
    pending_focus: Option<Field>,
    to_page: Option<Id>,
    edits: EditMap,
    query: Query,
    notice: Option<(String, Instant)>,
    mods: g::Modifiers,
    hovered: Instant,
    ui_dirty: bool,
    surfaces: crate::spaces::Surfaces,
}
impl Local {
    fn switch(&mut self, s: &mut Shell) {
        macro_rules! swap{($($field:ident),+)=>{$(mem::swap(&mut self.$field,&mut s.$field);)+}}
        swap!(
            grid,
            hits,
            keyboard,
            hover,
            mouse,
            pressed,
            stack,
            dock,
            using_dock,
            ws,
            focus,
            web_focus,
            pending_focus,
            to_page,
            edits,
            notice,
            mods,
            hovered,
            ui_dirty,
            surfaces
        );
        if let Some(local) = &mut self.pictures {
            mem::swap(local, &mut s.studio)
        }
        self.query.switch(&mut s.draft)
    }
}
#[derive(Clone, Copy)]
struct Request {
    surface: Id,
    tool: Tool,
    target: Target,
    side: Option<Side>,
    focus: Option<Field>,
    from: Presentation,
    anchor: Rect,
}
struct Child {
    launch: Request,
    handle: AnyWindowHandle,
    state: Option<Box<Local>>,
    queue: VecDeque<Notice>,
    bring: bool,
    joining: bool,
    top: bool,
    root: Layer,
    show: Option<Tool>,
    quick: Option<crate::lab::LabAction>,
    hidden: bool,
    focused: Option<Field>,
    picture: Option<(Target, std::sync::Arc<[u8]>)>,
    address: Option<String>,
}
#[derive(Default)]
pub struct Ports {
    pending: Option<Request>,
    child: Option<Child>,
    pub active: bool,
    pub owner: Option<AnyWindowHandle>,
    pub query_memory: HashMap<(Tool, Scope), String>,
    pub cached: HashMap<(Tool, Scope), f32>,
}
impl Ports {
    pub fn pending_notes(&self, cx: &g::App) -> HashSet<Id> {
        let Some(local) = self.child.as_ref().and_then(|p| p.state.as_ref()) else {
            return HashSet::new();
        };
        local
            .edits
            .iter()
            .filter_map(|(f, e)| match f {
                Field::Memo(t) if !e.read(cx).value().trim().is_empty() => Some(t.tab),
                _ => None,
            })
            .collect()
    }
    pub fn notes_in(&self, ws: Id, cx: &g::App) -> bool {
        self.child
            .as_ref()
            .and_then(|p| p.state.as_ref())
            .is_some_and(|local| {
                local.edits.iter().any(|(f, e)| match *f {
                    Field::Memo(t) => t.workspace == ws && !e.read(cx).value().trim().is_empty(),
                    Field::CompareMemo(id, _) => id == ws && !e.read(cx).value().trim().is_empty(),
                    Field::NoteEdit(s, _) | Field::Detached(s, _) => s.workspace == ws,
                    _ => false,
                })
            })
    }
    pub fn editor_changed(&mut self, f: Field) {
        if let Some(child) = self.child.as_mut().and_then(|x| x.state.as_mut())
            && child.edits.contains_key(&f)
        {
            child.ui_dirty = true
        }
    }
    pub fn occupied(&self) -> bool {
        self.pending.is_some() || self.child.is_some()
    }
    pub fn separate(&self, t: Tool) -> bool {
        !self.active
            && self
                .child
                .as_ref()
                .is_some_and(|v| group(v.launch.tool) == group(t) && group(t).is_some())
    }
    pub fn accepts(&self, tool: Tool) -> bool {
        self.child
            .as_ref()
            .is_some_and(|c| group(c.launch.tool) == group(tool))
    }
    pub fn id(&self) -> Option<Id> {
        self.active
            .then(|| self.child.as_ref().map(|v| v.launch.surface))
            .flatten()
    }
    pub fn target(&self) -> Option<Target> {
        self.active
            .then(|| self.child.as_ref().map(|v| v.launch.target))
            .flatten()
    }
    pub fn route(&mut self, t: Tool, target: Target) -> Fallible<bool> {
        if !self.separate(t) {
            return Ok(false);
        }
        let Some(child) = &mut self.child else {
            return Ok(false);
        };
        child.bring = true;
        if child.launch.target != target {
            return Err("此工具正在独立窗口处理原页面。原稿和任务已保留".into());
        }
        if child.launch.tool != t && detachable(&Sheet::Tool(t)) {
            child.show = Some(t)
        }
        Ok(true)
    }
    pub fn route_question(&mut self, t: Target, text: String) -> Fallible {
        if !self.route(Tool::Ai, t)? {
            return Err("当前没有独立的研究窗口".into());
        }
        let child = self.child.as_mut().ok_or("研究窗口已合回")?;
        if child.address.is_some() {
            return Err("上一项草稿正在交接".into());
        }
        child.address = Some(text);
        Ok(())
    }
    pub fn route_picture(&mut self, t: Target, png: std::sync::Arc<[u8]>) -> Fallible {
        if !self.route(Tool::Ai, t)? {
            return Err("请回到原网页添加图片".into());
        }
        let child = self.child.as_mut().ok_or("研究窗口已合回")?;
        if child.picture.is_some() {
            return Err("上一张图片正在处理".into());
        }
        child.picture = Some((t, png));
        Ok(())
    }
    pub fn route_quick(&mut self, t: Target, a: crate::lab::LabAction) -> Fallible {
        self.route(Tool::Ai, t)?;
        let child = self.child.as_mut().ok_or("研究窗口已合回")?;
        if child.quick.is_some() {
            return Err("上一项动作正在准备".into());
        }
        child.quick = Some(a);
        Ok(())
    }
}
fn matching(launch: Request, l: &Layer) -> bool {
    l.target == launch.target && l.what == Sheet::Tool(launch.tool)
}
impl Shell {
    /// All window-specific callbacks (including asynchronous dialogs) run
    /// through the actual invoking handle. A move preserves the input entity.
    pub fn in_surface<R>(
        &mut self,
        w: &mut Window,
        cx: &mut Cx,
        f: impl FnOnce(&mut Self, &mut Window, &mut Cx) -> R,
    ) -> R {
        if self.portal.active
            || self
                .portal
                .child
                .as_ref()
                .is_none_or(|a| a.handle.window_id() != w.window_handle().window_id())
        {
            return f(self, w, cx);
        }
        let mut local = self
            .portal
            .child
            .as_mut()
            .unwrap()
            .state
            .take()
            .expect("non-recursive panel callback");
        local.switch(self);
        self.portal.active = true;
        let result = f(self, w, cx);
        if self.stack.is_empty()
            && let Some(p) = &mut self.portal.child
            && !p.joining
        {
            self.stack.push(p.root.clone())
        }
        self.portal.active = false;
        local.switch(self);
        if let Some(child) = &mut self.portal.child {
            child.state = Some(local)
        }
        result
    }
    pub fn deliver(&mut self, n: Notice, w: &mut Window, cx: &mut Cx) -> Fallible {
        let transfer = matches!(&n,Notice::Library(r) if self.transfer_waiting(r.op));
        if let Some(p) = &mut self.portal.child
            && let Some(surface) = &mut p.state
        {
            let kind = group(p.launch.tool);
            let targeted = match &n {
                Notice::Library(res) => {
                    let token = matches!(&res.result,Ok(Update::Rows{token,..}) if *token==surface.query.token&&*token!=0);
                    token
                        || match kind {
                            Some(Group::Transfer) => transfer,
                            Some(Group::Notes) => {
                                surface
                                    .pictures
                                    .as_ref()
                                    .is_some_and(|v| v.requested(res.op))
                                    || self.notebook.writing(res.op)
                                    || self.books.waiting(res.op)
                                    || self.books.writing.contains_key(&res.op)
                            }
                            Some(Group::Research) => self.shared.borrow().lab_waiting(res.op),
                            _ => false,
                        }
                }
                Notice::Done(a, _) => {
                    a.target == p.launch.target
                        && kind == Some(Group::Notes)
                        && matches!(a.task, Purpose::Read | Purpose::Excerpt)
                }
                Notice::Removed(scope, ids) => {
                    surface
                        .query
                        .rows
                        .retain(|r| r.scope != *scope || !ids.contains(&r.id));
                    // Mirror the fence after any read already queued for the
                    // detached panel. It may rejoin the parent before it ticks.
                    p.queue.push_back(Notice::Removed(*scope, ids.clone()));
                    false
                }
                Notice::Exclusion(s, host) => {
                    p.queue.push_back(Notice::Exclusion(*s, host.clone()));
                    surface.query.rows.retain(|r| {
                        r.scope != *s
                            || !host.is_empty() && crate::navigation::host(&r.url) != *host
                    });
                    false
                }
                Notice::HistoryCleared(scope) => {
                    p.queue.push_back(Notice::HistoryCleared(*scope));
                    surface
                        .query
                        .rows
                        .retain(|r| r.scope != *scope || r.kind != zhi_data::Kind::History);
                    false
                }
                _ => false,
            };
            if targeted {
                self.portal.child.as_mut().unwrap().queue.push_back(n);
                return Ok(());
            }
        }
        self.on_notice(n, w, cx)
    }
    pub fn panel_key(
        &mut self,
        key: &str,
        ctrl: bool,
        shift: bool,
        alt: bool,
        w: &mut Window,
        cx: &mut Cx,
    ) -> bool {
        if !self.portal.active {
            return false;
        }
        if ctrl && key == "w" || alt && key == "f4" {
            self.run(entry(Op::Merge), self.fallback(), 2, w, cx);
            return true;
        }
        if self.studio_open() {
            return false;
        }
        if alt && key == "t" {
            self.run(entry(Op::Top), self.fallback(), 2, w, cx);
            return true;
        }
        if ctrl
            && matches!(key, "enter" | "s")
            && self
                .pop()
                .is_some_and(|l| l.what.tool() == Some(Tool::Note))
        {
            self.run(Intent::SaveNote, self.fallback(), 2, w, cx);
            return true;
        }
        if ctrl || alt || key == "f11" {
            return !matches!(
                key,
                "c" | "x"
                    | "a"
                    | "v"
                    | "z"
                    | "y"
                    | "backspace"
                    | "delete"
                    | "home"
                    | "end"
                    | "left"
                    | "right"
                    | "enter"
            ) || alt
                || shift && key == "enter";
        }
        false
    }
}
