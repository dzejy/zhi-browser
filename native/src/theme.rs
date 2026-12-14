//! Personal appearance, layout trial and workspace override. Preview state is
//! window-owned. A small typed change is sent to our SQLite owner, and only
//! the matching success receipt changes the shared settings and undo history.
use crate::{
    geometry::Rect,
    model::*,
    paint::{Palette, Wallpaper, solid},
    panel::{Panel, Tone},
    prefs::{self, ACCENTS, BASES, CODE_FONTS, FONTS, Layout, Prefs, Side, Style, Tool},
    runtime::Core,
    shell::{Cx, Shell},
    storage::{FLUSH_OP, Update},
    ui::*,
};
use gpui::{self as g, Window};
use std::{
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, mpsc},
};
mod edit;
mod effective;
mod files;
mod panel;
mod state;
#[cfg(test)]
mod tests;
pub use state::Look;
use state::{Change, Design, State};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Color,
    Wallpaper,
    Fonts,
    Motion,
    Shape,
    Keys,
    Profile,
    New,
    Import,
    Remove(usize),
    Erase,
}
impl Section {
    pub fn name(self) -> &'static str {
        match self {
            Self::Color => "自定颜色",
            Self::Wallpaper => "首页背景",
            Self::Fonts => "字体与排版",
            Self::Motion => "光影与雪景",
            Self::Shape => "栏位与尺寸",
            Self::Keys => "按键与停靠",
            Self::Profile => "个人布局",
            Self::New => "另存布局",
            Self::Import => "导入布局预览",
            Self::Remove(_) => "移除布局",
            Self::Erase => "恢复默认外观",
        }
    }
    pub fn modal(self) -> bool {
        matches!(self, Self::Remove(_) | Self::Erase)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Knob {
    Tabs,
    Rail,
    Bar,
    Address,
    Panels,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Destination {
    Personal,
    Workspace,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Area(Section),
    Previous,
    Preview,
    Destination(Destination),
    Commit,
    Undo,
    Redo,
    Trial(usize),
    Follow,
    SaveAs,
    Rename,
    Discard,
    Delete(usize),
    Export,
    Load(bool),
    Browse(bool),
    Reload,
    SetColor,
    Background,
    Face(u8, usize),
    Dim(Knob, i16),
    Order(Tool, i8),
    Priority(Tool),
    Top(Tool),
    HomeLeft,
    RemoveDock(Tool),
    DropLook,
    Reset,
    Style,
    Review,
    CancelPending,
    Restore,
}
pub fn hint(index: u8) -> &'static str {
    match index {
        0 => "布局名称",
        1 => "底色，例如 #122137",
        2 => "强调色，例如 #DC2626",
        3 => "本机 PNG、JPG 或 WebP 文档",
        4 => "本机 .zhilayout 文件",
        5 => "筛选工具名称",
        _ => "布局副本名称",
    }
}
fn is_editor(sheet: &Sheet) -> bool {
    matches!(
        sheet,
        Sheet::Tool(Tool::Theme | Tool::Layout) | Sheet::Decor(_) | Sheet::MenuItem(_)
    )
}
fn entry(op: Op) -> Intent {
    Intent::Decor(op)
}
fn go(section: Section) -> Intent {
    entry(Op::Area(section))
}
#[derive(Debug, Clone, PartialEq, Eq)]
enum Goal {
    Personal,
    Workspace,
    Follow,
    Switch(usize),
    Copy(String),
    Remove(usize),
}
impl Goal {
    fn title(&self) -> &'static str {
        match self {
            Self::Personal => "个人布局",
            Self::Workspace => "仅此工作区",
            Self::Follow => "跟随个人布局",
            Self::Switch(_) => "切换个人布局",
            Self::Copy(_) => "布局副本",
            Self::Remove(_) => "移除布局",
        }
    }
}
struct Edit {
    base: State,
    trial: Design,
    goal: Goal,
    past: Vec<(Design, Goal)>,
    future: Vec<(Design, Goal)>,
    label: String,
    preview: bool,
    error: String,
}
impl Edit {
    fn new(base: State) -> Self {
        let trial = base.design();
        let goal = if base.local.is_some() {
            Goal::Workspace
        } else {
            Goal::Personal
        };
        Self {
            base,
            trial,
            goal,
            past: vec![],
            future: vec![],
            label: String::new(),
            preview: true,
            error: String::new(),
        }
    }
    fn touched(&self) -> bool {
        self.trial != self.base.design()
            || match self.goal {
                Goal::Personal => false,
                Goal::Workspace => self.base.local.is_none(),
                _ => true,
            }
    }
    fn revise(&mut self, prior: (Design, Goal)) {
        if (&prior.0, &prior.1) == (&self.trial, &self.goal) {
            return;
        }
        self.past.push(prior);
        if self.past.len() > 32 {
            self.past.remove(0);
        }
        self.future.clear();
        self.error.clear();
        self.preview = true
    }
    fn change(&self, now: &State) -> Fallible<Change> {
        if self.base.ws != now.ws {
            return Err("布局来自另一个工作区".into());
        }
        if matches!(self.goal, Goal::Copy(_)) {
            let after = now.expected(&self.trial, &self.goal)?;
            return Ok(Change {
                before: now.clone(),
                after,
            });
        }
        let base = &self.base;
        let expected = base.expected(&self.trial, &self.goal)?;
        let delta = Change {
            before: base.clone(),
            after: expected,
        };
        delta.rebase(now)
    }
}
#[derive(Clone)]
struct Preview {
    stored: files::Stored,
    image: Rc<Wallpaper>,
}
enum Prepared {
    Layout(Box<Design>),
    Photo(files::Picture),
    Export(PathBuf),
}
struct Task {
    ws: Id,
    rx: mpsc::Receiver<Fallible<Prepared>>,
}
#[derive(Default)]
pub struct Workshop {
    draft: Option<Edit>,
    photo: Option<Preview>,
    job: Option<Task>,
    receipt: Option<u64>,
    picker: Option<Id>,
    pub fonts: Option<(usize, usize)>,
}
struct Save {
    owner: Id,
    version: u64,
    delta: Change,
    reverse: bool,
    photo: Option<Preview>,
}
#[derive(Default)]
pub struct Skin {
    pub proposal: Option<crate::configuration::Proposed>,
    images: effective::Images,
    pending: Option<Save>,
    last: Vec<Change>,
    receipts: std::collections::HashMap<Id, (Id, Fallible)>,
}
impl Skin {
    pub fn saving(&self) -> bool {
        self.pending.is_some() || self.proposal.is_some()
    }
    fn last(&self, ws: Id) -> Option<&Change> {
        self.last.iter().rev().find(|d| d.before.ws == ws)
    }
    fn check(&self) -> Fallible {
        if self.saving() {
            return Err("正在写入布局，请等候数据库回执".into());
        }
        Ok(())
    }
}
impl Core {
    fn request_design(
        &mut self,
        owner: Id,
        delta: Change,
        reverse: bool,
        photo: Option<Preview>,
    ) -> Fallible<Id> {
        self.skin.check()?;
        if delta.before == delta.after {
            return Err("没有需要保存的新调整".into());
        }
        let mut projected = self.b.snapshot();
        delta.after.apply(&mut projected)?;
        let root = self.root.clone();
        let new_image = photo.as_ref().map(|v| v.stored.clone());
        self.repaint();
        let version = self.version;
        self.store.run(0, version | FLUSH_OP, move |db| {
            let json = serde_json::to_string(&projected).map_err(|_| "显示配置编码失败")?;
            if let Some(photo) = new_image {
                photo.save(&root)?
            }
            db.save_state(&json).map_err(|e| e.to_string())?;
            Ok(Update::Persisted(version))
        })?;
        self.persist = version;
        self.skin.pending = Some(Save {
            owner,
            version,
            delta,
            reverse,
            photo,
        });
        Ok(version)
    }
    pub fn design_written(&mut self, version: u64, ok: bool) {
        if self
            .skin
            .pending
            .as_ref()
            .is_none_or(|p| p.version != version)
        {
            return;
        }
        let Save {
            owner,
            delta,
            reverse,
            photo,
            ..
        } = self.skin.pending.take().unwrap();
        let result = (|| -> Fallible {
            if !ok {
                return Err("写入失败。原布局不变，本窗口保留了预览，可重试".into());
            }
            let current = State::read(&self.b, delta.before.ws)?;
            let actual = delta.rebase(&current)?;
            actual.after.apply(&mut self.b)?;
            if let Some(p) = photo {
                self.skin.images.add(p.stored.key, p.image)
            }
            if reverse {
                if let Some(index) = self
                    .skin
                    .last
                    .iter()
                    .rposition(|d| d.before.ws == delta.before.ws)
                {
                    self.skin.last.remove(index);
                }
            } else {
                self.skin.last.push(actual);
                if self.skin.last.len() > 24 {
                    self.skin.last.remove(0);
                }
            }
            Ok(())
        })();
        if ok && result.is_err() {
            self.changed()
        } else {
            self.repaint()
        }
        self.skin.receipts.insert(owner, (version, result));
    }
}
impl Shell {
    pub fn design_response(&mut self, c: &mut Core, version: Id) {
        if !c
            .skin
            .receipts
            .get(&self.id)
            .is_some_and(|(n, _)| *n == version)
        {
            return;
        }
        let (_, result) = c.skin.receipts.remove(&self.id).unwrap();
        self.workshop.receipt = None;
        match result {
            Ok(()) => {
                if self.previewing() {
                    self.discard_design(c);
                    while self.stack.last().is_some_and(|l| is_editor(&l.what)) {
                        self.stack.pop();
                    }
                }
                self.say("已保存。可在主题或布局里撤销这次调整")
            }
            Err(e) => {
                if let Some(d) = &mut self.workshop.draft {
                    d.error = e.clone();
                    d.preview = false
                }
                self.say(e)
            }
        }
        self.ui_dirty = true
    }
    pub fn can_leave_design(&mut self) -> bool {
        if self.workshop.receipt.is_some() {
            self.say("正在写入外观，请等候回执");
            return false;
        }
        true
    }
}

#[cfg(feature = "qa")]
impl Shell {
    pub fn theme_trace(&self, c: &Core, w: &Window) -> serde_json::Value {
        let (look, layout, _) = self.appearance(c, w);
        let p = Palette::from_look(&look);
        let raw = c.b.look(self.ws);
        let hidden = raw
            .wallpaper
            .as_ref()
            .is_some_and(|v| c.skin.images.errors.contains_key(v));
        let pending = self.workshop.draft.as_ref();
        let wall = look.wallpaper.as_deref();
        let preview = wall.is_some_and(|k| {
            self.workshop
                .photo
                .as_ref()
                .is_some_and(|v| v.stored.key == k)
        });
        serde_json::json!({
            "style":format!("{:?}",look.style),"base":look.base,"snow":look.snow,"paused":look.paused,"banks":look.banks,"glass":look.glass,"accent":look.accent,
            "base_rgb":look.base(),"accent_rgb":look.accent(),"density":look.density,
            "dark":look.dark,"contrast":look.contrast,"reduced":look.reduced,"solid":look.solid,
            "wallpaper":wall.is_some(),"image_error":hidden,"image_loaded":preview||c.skin.images.lookup(wall).is_some(),
            "changing":self.workshop.job.is_some()||self.workshop.receipt.is_some(),
            "unsaved":pending.is_some_and(Edit::touched),"error":pending.is_some_and(|d|!d.error.is_empty()),
            "vertical":layout.vertical,"pinned":layout.pinned,"hidden":layout.hidden,"menu":layout.more,"left":layout.left,
            "foreground":p.text,"background":p.base,"focus":p.focus,"panel":p.panel,
            "selected":p.selected,"on":p.on,"raised":p.raised,"key":p.key,"accent_color":p.accent,"muted":p.muted
        })
    }
}
