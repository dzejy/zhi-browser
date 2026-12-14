//! One logical tab, one interactive host. A preview owns a real CEF page
//! without replacing the source, and can grow into a split or a normal tab.
use crate::{
    geometry::{Grid, Rect, rect},
    model::*,
    navigation::{self, HOME},
    paint::*,
    panel::{Panel, Tone},
    prefs::{Side, Tool},
    runtime::{Core, Notice, number, string},
    shell::{Cx, Shell, hwnd},
    ui::*,
};
use gpui::{self as g, Window};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    time::{Duration, Instant},
};
use zhi_engine::{Action, Event};
use zhi_intelligence::Target;

pub mod drag;
mod gestures;
mod lens;
mod map;
pub mod tabs;
pub mod windows;
pub use gestures::Gesture;
pub use tabs::{GroupOp, TabSection};
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Interaction {
    pub external_little: bool,
    pub alt_peek: bool,
    pub gestures: bool,
    pub right_close: bool,
    pub wheel_tabs: bool,
    pub right_wheel: bool,
    pub old_order: bool,
    pub new_adjacent: bool,
    pub prior_space: bool,
    pub pinned_width: u16,
    pub top: bool,
    pub archive_mini: bool,
    pub shell_mode: u8,
    pub edge: u8,
    pub right_drag: HashMap<String, Gesture>,
    pub new_on_empty: bool,
    pub double_empty: bool,
    pub close_policy: u8,
    pub double_click: u8,
    pub restore_session: bool,
}
impl Default for Interaction {
    fn default() -> Self {
        Self {
            external_little: false,
            alt_peek: true,
            gestures: false,
            right_close: false,
            wheel_tabs: false,
            right_wheel: true,
            old_order: false,
            new_adjacent: false,
            prior_space: false,
            pinned_width: 48,
            top: false,
            archive_mini: false,
            shell_mode: 0,
            edge: 0,
            right_drag: gestures::defaults(),
            new_on_empty: true,
            double_empty: false,
            close_policy: 0,
            double_click: 1,
            restore_session: true,
        }
    }
}
#[derive(Clone, Debug, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Way {
    Peek,
    Little,
    Web,
    Tab,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    Open(Way),
    OpenCopy(Way),
    BlankLittle,
    Promote,
    Compare,
    Little,
    BackToOrigin,
    Close,
    Top,
    Attach(Side),
    Detach,
    Handle,
    SetAside,
    SideRestore,
    Tool(Tool),
    Merge(Id),
    Send(Id),
    Tile,
    ConvertWeb,
    DuplicateSpace(Id),
    Hibernate(Id),
    PreviousSpace,
    Group(GroupOp),
    Preferences,
    Toggle(u8),
    Gesture(String, Gesture),
    TestGesture,
    BookmarkPanel,
    SideEntry(usize),
    DeleteSide(usize),
    RemoveAll,
    Files,
    Pdf,
    Clipboard(u8),
    DownloadImage,
    CancelDrag,
    Desktop,
    DesktopInput,
}
fn key(a: Op) -> Intent {
    Intent::SpaceOp(a)
}
pub fn open_way(kind: Way) -> Intent {
    key(Op::Open(kind))
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lens {
    pub tab: Id,
    pub origin: Target,
    pub way: Way,
    pub anchor: Rect,
    pub bounds: Rect,
    pub slot: Rect,
    pub dock: Option<Side>,
    pub active: bool,
}
impl Lens {
    pub fn new(tab: Id, origin: Target, way: Way, anchor: Rect) -> Self {
        Self {
            tab,
            origin,
            way,
            anchor,
            bounds: Rect::default(),
            slot: Rect::default(),
            dock: None,
            active: true,
        }
    }
}
#[derive(Clone, Copy, Debug, Default)]
pub enum WindowForm {
    #[default]
    Main,
    Little(Lens),
    Search,
    Panel,
    Pin,
}
impl WindowForm {
    pub fn main(self) -> bool {
        matches!(self, Self::Main)
    }
    pub fn size(self) -> (f32, f32) {
        match self {
            Self::Main => (1280., 820.),
            Self::Little(_) => (720., 692.),
            Self::Search => (694., 524.),
            Self::Panel => (490., 680.),
            Self::Pin => (518., 398.),
        }
    }
}
#[derive(Default)]
pub struct Hosts {
    pub(crate) cache: crate::shell::reserve::Cache,
    pub pins: HashMap<Id, std::sync::Arc<crate::screen::Paper>>,
    pub search: HashMap<Id, crate::search::Seed>,
    pub return_to: HashMap<Id, crate::shortcuts::Origin>,
    pub drop: HashMap<Id, drag::DropList>,
    pub forms: HashMap<Id, WindowForm>,
    pub top: HashSet<Id>,
    pub handles: HashMap<Id, isize>,
    pub recent: HashMap<Id, Id>,
    pub landing: HashMap<Id, Id>,
    pub remembered: HashMap<u8, (i32, i32, i32, i32)>,
}
impl Hosts {
    pub fn form(&self, win: Id) -> WindowForm {
        self.forms.get(&win).copied().unwrap_or_default()
    }
    pub fn detach(&mut self, win: Id) {
        self.pins.remove(&win);
        self.search.remove(&win);
        self.return_to.remove(&win);
        self.drop.remove(&win);
        self.forms.remove(&win);
        self.top.remove(&win);
        self.handles.remove(&win);
        self.recent.remove(&win);
        self.landing.remove(&win);
    }
}
#[derive(Default)]
pub struct Surfaces {
    pub parents: HashMap<Id, Lens>,
    pub external: VecDeque<crate::external::Launch>,
    pub form: WindowForm,
    pub lens: Option<Lens>,
    pub hidden: Option<Lens>,
    pub comparison: Option<Lens>,
    pub map: Option<(Id, Rect, Instant)>,
    pub map_close: Option<Instant>,
    pub quiet: Option<Intent>,
    pub previous: Id,
    pub positions: HashMap<Id, Rect>,
    pub closing: bool,
    pub right_scrolled: bool,
    pub collapse: HashSet<(Id, String)>,
    pub gesture_seen: String,
    pub last_selected: Option<Id>,
    pub focus_history: HashMap<Id, (bool, Option<Field>)>,
    pub key_before: Option<(usize, String)>,
    pub drag: Option<drag::Preview>,
    pub mru: Option<(Instant, Vec<Id>, usize)>,
    pub staged: Option<(Target, String)>,
}
impl Surfaces {
    pub fn new(c: &Core, window: Id) -> Self {
        let form = c.hosts.form(window);
        let lens = if let WindowForm::Little(l) = form {
            Some(l)
        } else {
            None
        };
        Self {
            form,
            lens,
            ..Default::default()
        }
    }
    pub fn little(&self) -> bool {
        matches!(self.form, WindowForm::Little(_))
    }
    pub fn overlay(&self) -> bool {
        self.lens
            .is_some_and(|l| l.dock.is_none() && l.way != Way::Little)
    }
    pub fn target(&self) -> Option<Id> {
        self.lens
            .filter(|l| l.active || l.dock.is_none())
            .map(|l| l.tab)
    }
}
impl Core {
    pub fn main_windows(&self) -> impl Iterator<Item = Id> + '_ {
        self.boxes
            .keys()
            .copied()
            .filter(|v| self.hosts.form(*v).main())
    }
    pub fn first_window(&self) -> Id {
        self.main_windows().min().unwrap_or(1)
    }
    pub fn reserve_window(&mut self, mode: WindowForm, owner: Id) -> Id {
        let id = self.next_window;
        self.next_window += 1;
        self.boxes.insert(id, VecDeque::new());
        self.hosts.forms.insert(id, mode);
        self.hosts.landing.insert(id, owner);
        id
    }
    pub fn lost_window(&mut self, window: Id) {
        let held = self
            .b
            .tabs
            .iter()
            .filter(|t| t.transient == Some(window))
            .map(|t| t.id)
            .collect::<Vec<_>>();
        for id in held {
            let _ = self.b.promote(id, window);
        }
        self.detach_shell(window);
        self.error(0, "窗口已关闭，原页面保留在所属工作区")
    }
}
impl Shell {
    pub fn context_tab<'a>(&self, b: &'a Browser) -> Option<&'a Tab> {
        if let Some(target) = self.portal.target() {
            return b.resolve(target).ok();
        }
        match self.surfaces.target() {
            Some(id) => b.tab(id).filter(|t| t.transient == Some(self.id)),
            None => b.current(self.ws),
        }
    }
    /// Check the exact document and owning host, including follow-on children.
    /// A stale panel never silently acquires a new page or environment.
    pub fn permits_target(&self, c: &Core, target: Target) -> bool {
        let Ok(t) = c.b.resolve(target) else {
            return false;
        };
        let origin = t
            .transient
            .or_else(|| c.b.space(target.workspace).map(|s| s.window));
        if origin == Some(self.id) {
            return true;
        }
        if matches!(self.surfaces.form, WindowForm::Panel | WindowForm::Search) {
            return c.hosts.landing.get(&self.id).copied() == origin
                && self.pop().is_some_and(|l| l.target == target);
        }
        false
    }
    pub fn lens_focus(&self, id: Id) -> bool {
        self.surfaces.lens.is_some_and(|l| l.tab == id)
    }
    pub fn focus_origin(&mut self, c: &mut Core, id: Id) -> Fallible {
        if let Some(l) = &mut self.surfaces.lens {
            l.active = l.tab == id;
            if l.active {
                return Ok(());
            }
            if l.dock.is_none() {
                return Err("请先关闭查阅层".into());
            }
        }
        if c.b.current(self.ws).is_none_or(|t| t.id != id) {
            c.b.focus_in(self.ws, id)?;
            c.changed()
        }
        Ok(())
    }
    pub fn surface_action(
        &mut self,
        c: &mut Core,
        a: Op,
        r: Rect,
        d: u8,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        use Op::*;
        match a {
            Open(_) | OpenCopy(_) | Promote | Compare | Little | BackToOrigin | Close
            | Attach(_) | Detach | SetAside | SideRestore | Tool(_) | Handle | ConvertWeb
            | Send(_) | BookmarkPanel | SideEntry(_) | DeleteSide(_) => {
                self.lens_action(c, a, r, d, w, cx)
            }
            Top | Merge(_) | Tile | Desktop | DesktopInput | BlankLittle => {
                self.window_action(c, a, r, w, cx)
            }
            DuplicateSpace(_) | Hibernate(_) | PreviousSpace => self.map_action(c, a, r, d, w, cx),
            Group(_) | RemoveAll => self.group_action(c, a, r, d, w, cx),
            Files => self.site_open_file(c, w, cx),
            Pdf => {
                let t = self.context_tab(&c.b).ok_or("请先打开普通网页")?.target();
                self.site_save_pdf(c, t, w, cx)
            }
            _ => self.gesture_action(c, a, r, d, w, cx),
        }
    }
}
