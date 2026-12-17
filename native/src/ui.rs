//! Native interaction vocabulary shared by both visual systems.
use crate::{
    geometry::Rect,
    model::{Id, NewIdentity, Tier},
    paint::{CLEAR, Drawing, Ink, Palette, WHITE, mix},
    prefs::{Side, Tool},
};
use gpui::MouseButton;
use std::time::Instant;
use zhi_intelligence::Target;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Field {
    SettingsQuery,
    Start,
    Glyph,
    Theme(u8),
    Caption,
    Finder,
    Chord,
    KeyQuery,
    Address,
    Search,
    Home,
    Lookup,
    Flash,
    Lens,
    Name,
    Line,
    Query,
    Title,
    Url,
    Folder,
    Question,
    Secret,
    Model,
    Endpoint,
    Provider,
    Engine,
    Alias,
    Find,
    Tag,
    Path,
    Memo(Target),
    NoteEdit(zhi_data::Scope, Id),
    Detached(zhi_data::Scope, Id),
    CompareMemo(Id, Id),
    Net(u8),
    Quote,
    Subscription,
    Lab(u8),
    Transfer(u8),
    Site(u8),
}
impl Field {
    pub fn multiline(self) -> bool {
        matches!(
            self,
            Self::Question
                | Self::Memo(..)
                | Self::NoteEdit(..)
                | Self::Detached(..)
                | Self::CompareMemo(..)
                | Self::Quote
                | Self::Lab(1 | 6 | 7 | 17 | 18 | 19 | 25 | 26 | 27)
                | Self::Site(2 | 3)
        )
    }
    pub fn input_height(self) -> f32 {
        match self {
            Self::Memo(..)
            | Self::NoteEdit(..)
            | Self::Detached(..)
            | Self::CompareMemo(..)
            | Self::Site(2 | 3) => 138.,
            Self::Question | Self::Quote | Self::Lab(1 | 6 | 7 | 17 | 18 | 19 | 25 | 26 | 27) => {
                96.
            }
            _ => 47.,
        }
    }
    pub fn secret(self) -> bool {
        matches!(
            self,
            Self::Secret | Self::Site(12) | Self::Transfer(7) | Self::Subscription
        )
    }
    pub fn hint(self) -> &'static str {
        use Field::*;
        match self {
            SettingsQuery => "搜索设置、工具或旧称",
            Start => "自定义主页网址",
            Glyph => "图标或简短标记（可选）",
            Theme(i) => crate::theme::hint(i),
            Caption => "文字标注，点选落字位置",
            Finder => "输入命令、网址，或查找本机资料",
            Chord => "Ctrl+Shift+K",
            KeyQuery => "查找命令或按键",
            Lens => "查阅网址或搜索",
            Lookup => "输入网址、搜索词或快捷词",
            Flash => "输入要查的内容",
            Address => "输入网址或搜索内容",
            Search => "独立搜索",
            Home => "搜索你想要的内容…",
            Name => "工作区名称",
            Line => "本机代理地址，留空跟随系统",
            Query => "搜索名称或内容",
            Title => "名称",
            Url => "网址",
            Folder => "文件夹",
            Question => "输入你的问题",
            Secret => "仅本机加密保存",
            Model => "模型 ID",
            Endpoint => "服务端点",
            Provider => "连接名称",
            Engine => "搜索模板，含 %s",
            Alias => "快捷词",
            Find => "在页面中查找",
            Tag => "标签或分组",
            Path => "路径",
            Net(i) => crate::network::hint(i),
            CompareMemo(..) | Memo(..) | NoteEdit(..) | Detached(..) => "写下批注或研究结论",
            Subscription => "加密保存的订阅地址",
            Quote => "选取要交接的原文，可粘贴一小段",
            Lab(i) => crate::lab::hint(i),
            Site(i) => crate::site::hint(i),
            Transfer(i) => crate::transfer::hint(i),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sheet {
    Center(crate::center::View),
    Catalog(crate::search::Catalog),
    Decor(crate::theme::Section),
    Notes(crate::notebook::View),
    Studio,
    Tool(Tool),
    Interactions,
    Stroke(String),
    DragImage,
    Collections(crate::spaces::TabSection),
    Create,
    Space(Id),
    Spaces,
    Tab(Id),
    Engine,
    Home,
    MoveLink(usize, usize),
    Group(usize),
    Link(usize, usize),
    Confirm(Confirm),
    ExternalFile(String),
    External(String),
    Map(Id),
    Route(Id),
    Record(u64),
    Permission(Id, Id),
    Study(crate::library::View),
    MenuItem(Tool),
    Category(usize),
    Identity(Id),
    HomeLinks,
    SearchPreferences,
    Keyboard,
    KeyEdit(usize),
    Global(usize),
}
impl Sheet {
    pub fn name(&self) -> &'static str {
        use Sheet::*;
        match self {
            Center(v) => v.name(),
            Catalog(s) => s.name(),
            Decor(s) => s.name(),
            Notes(v) => v.name(),
            Studio => "截图标注",
            Interactions => "鼠标与键盘",
            Stroke(_) => "分配手势",
            DragImage => "保存拖动的图片",
            Collections(v) => v.title(),
            Study(v) => v.title(),
            Tool(t) | MenuItem(t) => t.label(),
            Create => "新建工作区",
            Space(_) => "管理工作区",
            Spaces => "切换工作区",
            Tab(_) => "标签操作",
            Engine => "搜索引擎",
            Home => "新标签页设置",
            MoveLink(..) => "移到其他分类",
            Group(_) => "编辑分类",
            Link(..) => "导航链接",
            Confirm(_) => "请核对影响范围",
            ExternalFile(_) => "打开本地文档",
            External(_) => "选择打开环境",
            Map(_) => "工作区概览",
            Route(_) => "环境与线路",
            Record(_) => "资料详情",
            Permission(..) => "网页权限",
            Category(_) => "分类管理",
            Identity(_) => "环境详情",
            HomeLinks => "整理导航",
            SearchPreferences => "搜索与建议",
            Keyboard => "快捷键与桌面搜索",
            KeyEdit(_) => "编辑快捷键",
            Global(_) => "执行前核对",
        }
    }
    pub fn tool(&self) -> Option<Tool> {
        match self {
            Self::Tool(t) => Some(*t),
            _ => None,
        }
    }
    pub fn modal(&self) -> bool {
        matches!(self,Self::Decor(v)if v.modal())
            || matches!(self,Self::Notes(v)if v.modal())
            || matches!(
                self,
                Self::Studio
                    | Self::Collections(crate::spaces::TabSection::Review(..))
                    | Self::DragImage
                    | Self::Global(_)
                    | Self::ExternalFile(_)
                    | Self::Confirm(_)
                    | Self::Permission(..)
                    | Self::External(_)
            )
    }
    pub fn width(&self) -> f32 {
        use Tool::*;
        match self {
            Self::Study(_) | Self::Record(_) => 472.,
            Self::Map(_) => 308.,
            Self::Tab(_) | Self::Engine => 304.,
            Self::Space(_) => 354.,
            Self::Tool(Ai | Library | Read | Settings | Help | Agent | Import | Tasks | Layout) => {
                458.
            }
            Self::Tool(Menu | More) => 390.,
            Self::Tool(Find) => 384.,
            Self::Create => 402.,
            _ => 396.,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Confirm {
    ResetStats,
    ResetDirectory,
    Close(Id),
    RemoveSpace(Id),
    RemoveLink(usize, usize),
    RemoveGroup(usize),
    KeyReset,
    CloseLens(Id),
    ClearHistory,
    DeleteSession(Id),
    Exit,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flag {
    Dark,
    System,
    Contrast,
    Reduced,
    Solid,
    SnowPause,
    SnowLevel,
    Banks,
    Bookmarks,
    Independent,
    Vertical,
    RailSide,
    Clock,
    Links,
    Immersive,
    HideOnWeb,
    Restore,
    DoubleClose,
    Previous,
    CloseLast,
    Background,
    Idle,
    Pressure,
    Stats,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Accent(usize),
    Base(usize),
    Font(usize),
    Density(usize),
    Layout(usize),
    Style,
    Glass(i8),
    Icon(usize),
    Color(usize),
    Identity(NewIdentity),
    Zoom(i32),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabAction {
    Copy,
    Sleep,
    Protect,
    Duplicate,
    Pin(Tier),
    Select,
    CloseLeft,
    CloseRight,
    CloseOthers,
    CloseSame,
    Return,
    ToSplit,
    Rename,
    Back,
    Forward,
    Reload,
    Mute,
    LinkClean,
    Archive,
    Source,
    Save,
    Reset,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Intent {
    ExtensionButton(u8),
    Life(crate::lifetime::Op),
    Center(crate::center::Op),
    Directory(crate::directory::Op),
    Decor(crate::theme::Op),
    Paragraph(usize),
    Passage(usize, usize),
    FindCase,
    Draft(crate::notebook::Op),
    Panel(crate::portals::Op),
    Search(crate::search::Op),
    Binding(crate::shortcuts::KeyAction),
    Screen(crate::screen::Op),
    SpaceOp(crate::spaces::Op),
    Net(crate::network::NetAction),
    Book(crate::library::BookAction),
    Lab(crate::lab::LabAction),
    Transfer(crate::transfer::TransferAction),
    Site(crate::site::SiteAction),
    None,
    Move,
    Minimize,
    Maximize,
    Exit,
    Full,
    NewWindow,
    NewTab,
    Private,
    ToggleHome,
    Submit(Field),
    Focus(Field),
    Show(Sheet),
    Dismiss,
    Back,
    Dock(Side),
    Undock,
    Float,
    OpenAll,
    Tool(Tool),
    Customize(Tool, Option<Side>, bool, bool),
    Space(Id),
    Choose(Id),
    Close(Id),
    Tab(Id, TabAction),
    Reopen(usize),
    Switch(Id),
    Create,
    SaveSpace(Id),
    MoveSpace(Id, i8),
    SpaceWindow(Id),
    Accept(Confirm),
    Engine(usize),
    Quick(usize, usize),
    Group(usize),
    Flip(Flag),
    Pick(Pick),
    LinkSave(usize, usize),
    GroupSave(usize),
    UndoLinks,
    Bookmark(Id),
    RecordOpen(Id),
    Visit(Id),
    SaveNote,
    SaveStar,
    Excerpt,
    Copy(String),
    Navigate(String, bool),
    ChangeRoute(Id, String),
    AddRoute(Id),
    ApplyRoute(Id),
    Pair(Vec<Id>, bool),
    Unpair,
    SplitToggle(Id),
    Swap,
    SplitDirection,
    Gap(bool),
    ResizeDock,
    Find(bool),
    OpenExternal(Id),
    PreviewFile,
    Retry(Id),
    Grant(Id, bool),
    Bridge(bool),
    Reject(Id),
    Decide(Id, bool),
    PagePermission(Id, Id, bool),
    Takeover(Id),
    RestoreSpace(Id),
    Archive(Id),
    Resume(Id, bool),
    Checkpoint,
    SaveSession,
    Park,
    Mode(usize),
}
impl Intent {
    /// Visible controls belonging to the active search are a single click
    /// away, even while suggestions are open. Only called outside their
    /// bounds; it does not relax blocking for panels, documents or dialogs.
    pub fn outside_suggestions(&self) -> bool {
        self.primary()
            || matches!(
                self,
                Self::Focus(_)
                    | Self::ToggleHome
                    | Self::Show(Sheet::Home)
                    | Self::Submit(Field::Home | Field::Address | Field::Lens | Field::Search)
            )
    }
    pub fn primary(&self) -> bool {
        matches!(
            self,
            Self::Tool(_)
                | Self::ExtensionButton(_)
                | Self::Space(_)
                | Self::Show(Sheet::Create | Sheet::Spaces | Sheet::Engine)
                | Self::NewTab
                | Self::Full
                | Self::Minimize
                | Self::Maximize
                | Self::Exit
                | Self::Choose(_)
        )
    }
}
// A command can have several visible origins, even on the same plane.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Zone {
    #[default]
    Canvas,
    Title,
    Toolbar,
    Bookmarks,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Spot {
    depth: u8,
    zone: Zone,
    ordinal: usize,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ControlMark {
    pub action: Intent,
    pub spot: Spot,
}
#[derive(Clone, Debug)]
pub struct Hit {
    pub r: Rect,
    pub action: Intent,
    pub label: String,
    pub depth: u8,
    pub spot: Spot,
}
impl Hit {
    pub fn mark(&self) -> ControlMark {
        ControlMark {
            action: self.action.clone(),
            spot: self.spot,
        }
    }
    pub fn is_marked(&self, m: &ControlMark) -> bool {
        self.spot == m.spot && self.action == m.action
    }
}
#[derive(Clone, Copy)]
pub struct EditSlot {
    pub id: Field,
    pub r: Rect,
    pub pt: f32,
    pub color: Ink,
}
#[derive(Default)]
pub struct Plane {
    pub tab_light: Option<crate::chrome::light::Beam>,
    pub reports: Vec<crate::a11y::Report>,
    pub art: Drawing,
    pub inputs: Vec<EditSlot>,
    pub hits: Vec<Hit>,
    pub depth: u8,
    pub zone: Zone,
    pub hover: Option<ControlMark>,
    pub pressed: Option<ControlMark>,
    pub keyboard: Option<ControlMark>,
}
impl Plane {
    pub fn new(
        depth: u8,
        hover: &Option<ControlMark>,
        pressed: &Option<Press>,
        keyboard: &Option<ControlMark>,
    ) -> Self {
        Self {
            depth,
            hover: hover.clone(),
            pressed: pressed.as_ref().map(|p| p.hit.mark()),
            keyboard: keyboard.clone(),
            ..Self::default()
        }
    }
    pub fn hit(&mut self, r: Rect, action: Intent, label: impl Into<String>) {
        if !r.visible() {
            return;
        }
        let spot = Spot {
            depth: self.depth,
            zone: self.zone,
            ordinal: self
                .hits
                .iter()
                .filter(|h| h.spot.zone == self.zone && h.action == action)
                .count(),
        };
        if self
            .keyboard
            .as_ref()
            .is_some_and(|m| m.action == action && m.spot == spot)
            && !matches!(action, Intent::None | Intent::Move)
        {
            self.art.edge(r.pad(0.5), 5., CLEAR, 0x091429ff, 3.4);
            self.art.edge(r.pad(1.4), 4., CLEAR, 0xe5f8ffff, 1.7);
        }
        self.hits.push(Hit {
            r,
            action,
            label: label.into(),
            depth: self.depth,
            spot,
        });
    }
    fn targeted(&self, mark: &Option<ControlMark>, i: &Intent) -> bool {
        mark.as_ref().is_some_and(|a| {
            a.spot.depth == self.depth && a.spot.zone == self.zone && &a.action == i
        })
    }
    pub fn hot(&self, i: &Intent) -> bool {
        self.targeted(&self.hover, i) || self.targeted(&self.keyboard, i)
    }
    pub fn down(&self, i: &Intent) -> bool {
        self.targeted(&self.pressed, i)
    }
    pub fn field(&mut self, r: Rect, id: Field, pt: f32, color: Ink) {
        self.padded_field(r, r, id, pt, color)
    }
    pub fn padded_field(&mut self, hit: Rect, r: Rect, id: Field, pt: f32, color: Ink) {
        if r.w < 8. || r.h < 8. {
            return;
        }
        self.inputs.push(EditSlot { id, r, pt, color });
        self.hit(hit, Intent::Focus(id), id.hint())
    }
    pub fn key(&mut self, p: Palette, r: Rect, action: Intent, label: &str, sel: bool) {
        let hot = self.hot(&action);
        let down = self.down(&action);
        let button = if down && !p.reduced {
            r.pad(1.).moved(0., 1.)
        } else {
            r
        };
        let base = if sel {
            p.selected
        } else if hot {
            p.raised
        } else {
            p.key
        };
        let ink = if sel { p.on } else { p.text };
        let radius = if p.lumen { 8. } else { 4. };
        let border = if hot || sel {
            p.accent
        } else if p.strong {
            p.outline
        } else {
            p.line
        };
        if p.lumen {
            self.art.sheen(
                button,
                radius,
                mix(base, WHITE, if down || sel { 0. } else { 0.044 }),
                base,
                160.,
                border,
            );
            if hot {
                self.art.box_(button.last(2.).inset(8., 0.), 1., p.focus)
            }
        } else {
            self.art.edge(button, radius, base, border, 1.);
            if sel {
                self.art.box_(button.left(3.).inset(0., 5.), 1.5, p.focus)
            }
        }
        self.art.middle(
            button.inset(5., 0.),
            label,
            if r.w < 80. { 12. } else { 13. },
            if sel { 650. } else { 500. },
            ink,
        );
        self.hit(r, action, label)
    }
}
#[derive(Clone)]
pub struct Press {
    pub hit: Hit,
    pub pos: (f32, f32),
    pub button: MouseButton,
    pub drag: bool,
    pub count: usize,
}
#[derive(Clone)]
pub struct Layer {
    pub internal: bool,
    pub stamp: u64,
    pub origin: Option<Spot>,
    pub board: crate::rich_text::Board,
    pub presentation: crate::portals::Presentation,
    pub return_to: Option<(crate::portals::Presentation, Option<Side>, f32)>,
    pub network: Option<Box<crate::network::NetWindow>>,
    pub what: Sheet,
    pub anchor: Intent,
    pub fallback: Rect,
    pub target: Target,
    pub scroll: f32,
    pub cap: f32,
    pub bounds: Rect,
    pub source: Option<Field>,
    pub mode: usize,
    pub since: Instant,
    pub keyboard: bool,
    pub parent_row: bool,
}
impl Layer {
    pub fn new(
        what: Sheet,
        anchor: Intent,
        fallback: Rect,
        target: Target,
        source: Option<Field>,
    ) -> Self {
        Self {
            internal: false,
            stamp: 0,
            origin: None,
            board: Default::default(),
            presentation: Default::default(),
            return_to: None,
            network: None,
            what,
            anchor,
            fallback,
            target,
            scroll: 0.,
            cap: 0.,
            bounds: Rect::default(),
            source,
            mode: 0,
            since: Instant::now(),
            keyboard: false,
            parent_row: false,
        }
    }
    pub fn resolve(&self, hits: &[Hit]) -> Rect {
        if self.parent_row {
            return self.fallback;
        }
        // Never teleport a panel across the window when its toolbar item
        // overflows or an alternate surface temporarily disappears.
        if let Some(spot) = self.origin {
            return hits
                .iter()
                .find(|h| h.spot == spot && h.action == self.anchor)
                .map_or(self.fallback, |h| h.r);
        }
        let mut options = hits
            .iter()
            .filter(|h| h.action == self.anchor && h.depth == 0);
        let Some(first) = options.next() else {
            return self.fallback;
        };
        if options.next().is_some() {
            self.fallback
        } else {
            first.r
        }
    }
    pub fn scroll_by(&mut self, delta: f32) {
        self.scroll = (self.scroll - delta).clamp(0., self.cap)
    }
}
pub fn current_hit(hits: &[Hit], point: (f32, f32), popup: Option<&Layer>) -> Option<Hit> {
    let (x, y) = point;
    let h = hits.iter().rev().find(|b| b.r.contains(x, y))?;
    if let Some(layer) = popup
        && h.depth < 2
        && !layer.internal
        && (layer.what.modal()
            || !h.action.primary()
                && !(h.depth == 0
                    && !layer.bounds.contains(x, y)
                    && matches!(
                        h.action,
                        Intent::Focus(Field::Address | Field::Search | Field::Home)
                    )))
    {
        return None;
    }
    Some(h.clone())
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::rect;
    #[test]
    fn repeated_commands_keep_their_physical_origin() {
        let action = Intent::Tool(Tool::Menu);
        let original = rect(9., 53., 41., 41.);
        let target = Target {
            workspace: 1,
            environment: 2,
            tab: 3,
            document: 4,
        };
        let mut ui = Plane {
            zone: Zone::Title,
            ..Default::default()
        };
        ui.hit(rect(1190., 4., 38., 35.), action.clone(), "菜单");
        ui.zone = Zone::Toolbar;
        ui.hit(original, action.clone(), "菜单");
        ui.hit(rect(1100., 53., 41., 41.), action.clone(), "菜单");
        let focus = ui.hits[1].mark();
        assert_eq!(ui.hits.iter().position(|h| h.is_marked(&focus)), Some(1));
        assert_eq!(ui.hits.iter().filter(|h| h.is_marked(&focus)).count(), 1);
        let mut menu = Layer::new(
            Sheet::Tool(Tool::Menu),
            action.clone(),
            original,
            target,
            None,
        );
        menu.origin = Some(focus.spot);
        assert_eq!(menu.resolve(&ui.hits), original);
        let resized = rect(4., 55., 36., 34.);
        ui.hits[1].r = resized;
        assert_eq!(menu.resolve(&ui.hits), resized);
        assert_eq!(menu.resolve(&ui.hits[..1]), original);
        let mut hover = Plane::new(0, &Some(focus), &None, &None);
        hover.zone = Zone::Title;
        assert!(!hover.hot(&action));
        hover.zone = Zone::Toolbar;
        assert!(hover.hot(&action));
    }
    #[test]
    fn padded_fields_accept_one_click_without_clicking_through_popups() {
        let target = Target {
            workspace: 1,
            environment: 2,
            tab: 3,
            document: 4,
        };
        let area = rect(200., 50., 330., 46.);
        let mut layer = Layer::new(
            Sheet::Tool(Tool::Quick),
            Intent::Tool(Tool::Quick),
            rect(110., 50., 44., 46.),
            target,
            None,
        );
        for id in [Field::Address, Field::Search, Field::Home] {
            let mut p = Plane::default();
            p.padded_field(area, area.inset(12., 4.), id, 15., 0xffffffff);
            let edge = (202., 51.);
            layer.bounds = rect(110., 98., 375., 200.);
            layer.what = Sheet::Tool(Tool::Quick);
            assert_eq!(
                current_hit(&p.hits, edge, Some(&layer)).unwrap().action,
                Intent::Focus(id)
            );
            layer.what = Sheet::Confirm(Confirm::Exit);
            assert!(current_hit(&p.hits, edge, Some(&layer)).is_none());
            layer.what = Sheet::Tool(Tool::Quick);
            layer.bounds = area;
            assert!(current_hit(&p.hits, edge, Some(&layer)).is_none());
        }
    }

    #[test]
    fn upper_engine_and_home_capsule_are_independent() {
        let mut p = Plane::default();
        let action = Intent::Show(Sheet::Engine);
        p.zone = Zone::Canvas;
        p.hit(rect(320., 300., 110., 48.), action.clone(), "首页搜索引擎");
        p.zone = Zone::Toolbar;
        p.hit(rect(971., 53., 47., 48.), action.clone(), "搜索引擎");
        let mut panel = Layer::new(
            Sheet::Engine,
            action,
            p.hits[1].r,
            Target {
                workspace: 2,
                environment: 1,
                tab: 2,
                document: 1,
            },
            None,
        );
        panel.origin = Some(p.hits[1].spot);
        assert_eq!(panel.resolve(&p.hits).y, 53.);
        let m = p.hits[1].mark();
        assert!(!p.hits[0].is_marked(&m));
        assert!(p.hits[1].is_marked(&m))
    }
}

#[cfg(test)]
mod inline_commands {
    use super::*;
    #[test]
    fn snow_and_search_are_direct_without_popup_clickthrough() {
        for action in [
            Intent::ToggleHome,
            Intent::Submit(Field::Home),
            Intent::Show(Sheet::Home),
            Intent::Show(Sheet::Engine),
        ] {
            assert!(action.outside_suggestions());
        }
        for action in [
            Intent::Quick(0, 1),
            Intent::Bookmark(2),
            Intent::Accept(Confirm::Exit),
            Intent::Takeover(1),
            Intent::None,
        ] {
            assert!(!action.outside_suggestions());
        }
        assert!(!Intent::ToggleHome.primary());
    }
}
