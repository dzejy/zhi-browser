//! Region selection and review stay inside the browser. Source pixels never
//! come from the desktop, adjacent panes or an application's screen DC.
use crate::{
    geometry::{Grid, Rect, rect},
    model::*,
    paint::{Palette, WHITE, opacity, raster, solid},
    panel::{Panel, Tone},
    prefs::Tool,
    runtime::{Core, Purpose, record},
    shell::{Cx, Shell},
    spaces::WindowForm,
    storage::{Response, Update},
    ui::*,
};
use gpui::{self as g, Window};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{self, Receiver, TryRecvError},
    },
    time::Instant,
};
use zhi_data::{Kind, Scope};
use zhi_engine::{Event, PageAction};
use zhi_intelligence::Target;
mod display;
mod input;
mod pixels;
#[cfg(test)]
mod tests;
mod workflow;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Brush {
    Hand,
    Crop,
    Frame,
    Arrow,
    Pen,
    Light,
    Pixel,
    #[default]
    Mask,
    Text,
}
impl Brush {
    fn label(self) -> &'static str {
        match self {
            Self::Hand => "平移",
            Self::Crop => "裁剪",
            Self::Frame => "方框",
            Self::Arrow => "箭头",
            Self::Pen => "画笔",
            Self::Light => "高亮",
            Self::Pixel => "马赛克",
            Self::Mask => "遮挡",
            Self::Text => "文字",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Visible,
    Long,
    Region,
    Pin,
    Stop,
    Inspect,
    Discard,
    Back,
    Preview,
    Return,
    Confirm,
    Apply,
    Picture,
    Brush(Brush),
    Color(usize),
    Weight,
    Zoom(i8),
    Fit,
    Undo,
    Redo,
    Copy,
    Save,
    Note,
    Ai,
    Agent,
    OnTop,
    Close,
    Attachment(Id, u64),
    New,
    Folder,
    Revert,
}
fn cmd(op: Op) -> Intent {
    Intent::Screen(op)
}
fn scope(t: Target) -> Scope {
    Scope {
        workspace: t.workspace,
        environment: t.environment,
    }
}
type Pt = (u32, u32);
const COLORS: [u32; 6] = [0xf5424c, 0xffaa00, 0x24b26b, 0x0078ee, 0xf9fafb, 0x19222e];
#[derive(Clone)]
struct Mark {
    brush: Brush,
    path: Vec<Pt>,
    rgb: u32,
    weight: u8,
    text: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum From {
    Page(bool),
    Box,
    Note(Id, u64),
}
enum Input {
    Body(String),
    Note(Vec<u8>),
}
#[derive(Clone)]
struct Source {
    target: Target,
    origin: From,
    title: String,
    pin: bool,
}
struct Selection {
    target: Target,
    view: Rect,
    dpi: f32,
    at: Option<(f32, f32)>,
    chosen: Option<Rect>,
}
struct Pending {
    source: Source,
    id: Id,
}
struct Edit {
    source: Source,
    task: Receiver<Fallible<pixels::Output>>,
    first: bool,
}
struct Canvas {
    original: Arc<pixels::Raw>,
    image: Arc<Paper>,
    marks: Vec<Mark>,
    redo: Vec<Mark>,
    source: Source,
}
pub struct Paper {
    attachment: Option<(Scope, Id)>,
    png: Arc<[u8]>,
    tiles: Vec<(Rect, Arc<g::RenderImage>)>,
    w: u32,
    h: u32,
    _memory: Arc<pixels::Reservation>,
}
impl Paper {
    fn release(self: Arc<Self>, w: &mut Window, cx: &mut Cx) {
        if let Ok(pic) = Arc::try_unwrap(self) {
            for (_, tile) in pic.tiles {
                cx.drop_image(tile, Some(w));
            }
        }
    }
}
#[derive(Default)]
pub struct Studio {
    shot: Option<Canvas>,
    pin: Option<Arc<Paper>>,
    pending: Option<Pending>,
    editing: Option<Edit>,
    region: Option<Selection>,
    approved: Option<Arc<[u8]>>,
    brush: Brush,
    color: usize,
    weight: u8,
    stroke: Option<Mark>,
    last: Option<Instant>,
    area: Rect,
    canvas: Rect,
    pan: (f32, f32),
    start: Option<((f32, f32), (f32, f32))>,
    zoom: f32,
    proof: bool,
    saved: Option<PathBuf>,
    saving: Option<Receiver<Fallible<PathBuf>>>,
    writing: Option<Id>,
    note: Option<Id>,
    error: String,
    keypoint: Option<(f32, f32)>,
    keyboard_start: bool,
    pending_discard: bool,
}
impl Studio {
    #[cfg(feature = "qa")]
    pub fn trace(&self) -> serde_json::Value {
        let doc = self.shot.as_ref();
        serde_json::json!({"busy":self.busy(),"proof":self.proof,"choosing":self.region.is_some(),"pin":self.pin.is_some(),
            "owner":doc.map(|v|[v.source.target.tab,v.source.target.document]),
            "size":self.image().ok().map(|img|[img.w,img.h]),"edits":doc.map(|v|v.marks.len()),"selected":self.approved.is_some(),
            "note":self.note,"saved":self.saved.is_some(),"error":!self.error.is_empty()})
    }
    fn touch(&mut self) {
        self.last = Some(Instant::now())
    }
    pub fn writing(&self) -> bool {
        self.writing.is_some() || self.saving.is_some()
    }
    fn busy(&self) -> bool {
        self.editing.is_some()
            || self.pending.is_some()
            || self.saving.is_some()
            || self.writing.is_some()
    }
    fn available(&self) -> Fallible {
        if self.busy() {
            Err("正在处理当前图片，请稍候".into())
        } else {
            Ok(())
        }
    }
    fn reset_view(&mut self) {
        self.canvas = Rect::default();
        self.zoom = 0.;
        self.pan = (0., 0.);
        self.keypoint = None;
        self.start = None;
        self.stroke = None;
        self.keyboard_start = false;
    }
    fn image(&self) -> Fallible<&Arc<Paper>> {
        self.pin
            .as_ref()
            .or_else(|| self.shot.as_ref().map(|v| &v.image))
            .ok_or_else(|| "图片已关闭或到期".into())
    }
    fn begin(
        &mut self,
        source: Source,
        first: bool,
        op: impl FnOnce() -> Fallible<pixels::Output> + Send + 'static,
    ) -> Fallible {
        self.available()?;
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("zhi-screen-edit".into())
            .spawn(move || {
                let _ = tx.send(op());
            })
            .map_err(|_| "本机暂时无法处理图像，请稍后重试")?;
        self.editing = Some(Edit {
            source,
            task: rx,
            first,
        });
        self.error.clear();
        self.approved = None;
        self.touch();
        Ok(())
    }
    fn edit(&mut self, verb: Op, insert: Option<Mark>) -> Fallible {
        self.available()?;
        let shot = self.shot.as_ref().ok_or("没有可编辑的截图")?;
        let mut marks = shot.marks.clone();
        let mut redo = shot.redo.clone();
        match verb {
            Op::Undo => redo.push(marks.pop().ok_or("已经是初始图像")?),
            Op::Redo => marks.push(redo.pop().ok_or("没有可重做的操作")?),
            Op::Apply => {
                marks.push(insert.ok_or("请先标注")?);
                redo.clear()
            }
            _ => return Err("选择了无效的编辑工具".into()),
        }
        let raw = shot.original.clone();
        self.begin(shot.source.clone(), false, move || {
            pixels::flatten(raw, marks, redo)
        })
    }
    pub(crate) fn requested(&self, op: Id) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|v| v.id == op && matches!(v.source.origin, From::Note(..)))
    }
    pub(crate) fn loading_attachment(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|v| matches!(v.source.origin, From::Note(..)))
            || self
                .editing
                .as_ref()
                .is_some_and(|v| matches!(v.source.origin, From::Note(..)))
    }
    pub(crate) fn drop_shot(&mut self, w: &mut Window, cx: &mut Cx) {
        self.pending = None;
        self.editing = None;
        self.approved = None;
        self.region = None;
        self.proof = false;
        self.saved = None;
        self.note = None;
        self.pending_discard = false;
        self.error.clear();
        self.reset_view();
        if let Some(v) = self.shot.take() {
            v.image.release(w, cx)
        }
    }
}

impl Shell {
    pub fn pinned_image(&self) -> bool {
        matches!(self.surfaces.form, WindowForm::Pin)
    }
    pub fn studio_open(&self) -> bool {
        self.stack.last().is_some_and(|l| l.what == Sheet::Studio)
    }
    pub fn agent_screen(&self, target: Target) -> Fallible<Arc<[u8]>> {
        let s = &self.studio;
        let Some(doc) = &s.shot else {
            return Err("请先在截图预览中选定一张打码后的可见区或框选图".into());
        };
        if doc.source.target != target
            || !matches!(doc.source.origin, From::Page(false) | From::Box)
            || s.busy()
            || s.stroke.is_some()
            || s.last.is_none_or(|time| time.elapsed().as_secs() >= 900)
        {
            return Err("截图已变化或与原网页不一致，请重新选择".into());
        }
        s.approved
            .clone()
            .ok_or_else(|| "请在截图预览中选择供本次核对的图片".into())
    }
    pub fn studio_back(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.studio.region.is_some() {
            self.studio.drop_shot(w, cx)
        }
        self.studio.stroke = None;
        self.studio.region = None;
        self.studio.keypoint = None;
        self.studio.start = None;
        self.studio.keyboard_start = false;
        self.studio.pending_discard = false;
        self.studio.proof = false;
        if self.studio_open() {
            self.stack.pop();
            if self.portal.active
                && self
                    .studio
                    .shot
                    .as_ref()
                    .is_some_and(|s| matches!(s.source.origin, From::Note(..)))
            {
                self.studio.drop_shot(w, cx)
            }
        }
        self.keyboard = None;
        self.for_shell(w, cx);
        cx.notify()
    }
    fn open_studio(&mut self, target: Target, w: &mut Window, cx: &mut Cx) {
        if !self.studio_open() {
            self.stack.push(Layer::new(
                Sheet::Studio,
                Intent::Tool(Tool::Screenshot),
                self.anchor(&Intent::Tool(Tool::Screenshot)),
                target,
                None,
            ))
        }
        self.keyboard = None;
        self.pending_focus = None;
        self.for_shell(w, cx);
        self.studio.touch();
        cx.notify()
    }
    fn can_shoot(&self, c: &Core, t: Target) -> Fallible {
        let doc = c.b.resolve(t)?;
        if !self.permits_target(c, t)
            || !self.surfaces.positions.contains_key(&t.tab)
            || !c.site_visible(t.tab)
        {
            return Err("请回到原格并让目标网页可见".into());
        }
        if c.b.private(t.tab) {
            return Err("无痕和临时身份不建立截图草稿".into());
        }
        if doc.internal() || !doc.live() || doc.act.loading || doc.act.doc == 0 {
            return Err("请等待网页就绪再截图".into());
        }
        if doc.act.controlled {
            return Err("请先取回此页控制，再核对截图区域".into());
        }
        if doc.act.restricted {
            return Err("当前页面受保护，不能截图".into());
        }
        if self.studio.shot.is_some() {
            return Err("请先处理已有截图，保存或清理后再开始".into());
        }
        self.studio.available()
    }
    fn take_image(&mut self, c: &mut Core, target: Target, op: Op) -> Fallible {
        self.can_shoot(c, target)?;
        let full = op == Op::Long;
        let origin = if op == Op::Region {
            From::Box
        } else {
            From::Page(full)
        };
        let source = Source {
            target,
            origin,
            pin: op == Op::Pin,
            title: c.b.resolve(target)?.display().chars().take(96).collect(),
        };
        let id = c.page(
            self.id,
            target,
            PageAction::Screenshot { full },
            Purpose::Screen(full),
            0,
        )?;
        self.studio.error.clear();
        self.studio.pending = Some(Pending { source, id });
        self.studio.touch();
        Ok(())
    }
    pub fn screen_done(&mut self, target: Target, mut e: Event, full: bool) -> Fallible {
        if self
            .studio
            .pending
            .as_ref()
            .is_none_or(|job| job.id != e.request)
        {
            return Ok(());
        }
        let source = self.studio.pending.take().unwrap().source;
        if e.kind == "error" {
            let message = e.data["message"].as_str().unwrap_or("截图没有完成");
            if source.origin == From::Box {
                self.studio.region = None
            }
            self.studio.error = format!("{message}。页面未滚动，可重新框选或改截可见区");
            return Err(self.studio.error.clone());
        }
        if e.kind != "screenshot"
            || target != source.target
            || e.doc != target.document
            || e.tab != target.tab
            || e.env != target.environment
            || e.data["full"].as_bool() != Some(full)
            || e.data["region"].as_bool().unwrap_or(false)
        {
            self.studio.region = None;
            return Err("截图与目标不一致，未采用".into());
        }
        let serde_json::Value::String(encoded) = e.data["png"].take() else {
            self.studio.region = None;
            return Err("没有收到完整图像".into());
        };
        self.studio
            .begin(source, true, move || pixels::decode(Input::Body(encoded)))
    }
    pub fn screen_exclusion(&mut self, c: &Core, s: Scope, host: &str) {
        if self.studio.shot.as_ref().is_some_and(|doc| {
            scope(doc.source.target) == s
                && (host.is_empty()
                    || c.b
                        .resolve(doc.source.target)
                        .map_or(true, |t| crate::navigation::host(&t.url) == host))
        }) {
            self.studio.approved = None;
        }
    }
    pub fn screen_revoked(
        &mut self,
        s: Scope,
        records: &std::collections::HashSet<Id>,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        if self.studio.note.is_some_and(|id| records.contains(&id))
            && self
                .studio
                .shot
                .as_ref()
                .is_some_and(|v| scope(v.source.target) == s)
        {
            self.studio.note = None;
        }
        if self.studio.pin.as_ref().is_some_and(|v| {
            v.attachment
                .is_some_and(|(source, id)| s == source && records.contains(&id))
        }) {
            let shared = self.shared.clone();
            self.unpin(&mut shared.borrow_mut(), w, cx);
            return;
        }
        let invalid = |src: &Source| {
            scope(src.target) == s && matches!(src.origin,From::Note(id,_)if records.contains(&id))
        };
        if self
            .studio
            .shot
            .as_ref()
            .is_some_and(|v| invalid(&v.source))
            || self
                .studio
                .pending
                .as_ref()
                .is_some_and(|v| invalid(&v.source))
            || self
                .studio
                .editing
                .as_ref()
                .is_some_and(|v| invalid(&v.source))
        {
            self.studio.drop_shot(w, cx);
            if self.studio_open() {
                self.studio_back(w, cx)
            }
        }
    }
    pub fn screen_idle(&mut self, w: &mut Window, cx: &mut Cx) {
        let completed = self
            .studio
            .editing
            .as_ref()
            .and_then(|op| match op.task.try_recv() {
                Ok(out) => Some(out),
                Err(TryRecvError::Empty) => None,
                Err(_) => Some(Err("图像处理未完成，已保留上次结果".into())),
            });
        if let Some(result) = completed {
            let job = self.studio.editing.take().unwrap();
            let was_selecting = job.first && job.source.origin == From::Box;
            if let Err(e) = self.install_render(job, result, w, cx) {
                if was_selecting {
                    self.studio.region = None
                }
                self.studio.error = e.clone();
                self.say(e)
            }
            cx.notify()
        }
        if let Some(rx) = self.studio.saving.as_ref() {
            let result = match rx.try_recv() {
                Ok(r) => Some(r),
                Err(TryRecvError::Empty) => None,
                Err(_) => Some(Err("图片写入中断，请核对目标位置".into())),
            };
            if let Some(result) = result {
                self.studio.saving = None;
                match result {
                    Ok(path) => {
                        self.say(format!("已保存到 {}", path.display()));
                        self.studio.saved = Some(path)
                    }
                    Err(e) => {
                        self.studio.error = e.clone();
                        self.say(e)
                    }
                }
                cx.notify()
            }
        }
        if self.pinned_image() {
            return;
        }
        if self.studio.region.as_ref().is_some_and(|s| {
            self.surfaces.positions.get(&s.target.tab) != Some(&s.view)
                || s.dpi != w.scale_factor()
                || self.shared.borrow().b.resolve(s.target).is_err()
        }) {
            let active = self.studio_open();
            self.studio.drop_shot(w, cx);
            if active {
                self.studio_back(w, cx)
            }
            self.say("页面、尺寸或显示器已变化，请重新框选")
        }
        if let Some(doc) = self.studio.shot.as_ref() {
            if self.studio.approved.is_some() && {
                let c = self.shared.borrow();
                !self.permits_target(&c, doc.source.target)
                    || c.b
                        .resolve(doc.source.target)
                        .is_ok_and(|t| t.act.restricted)
            } {
                self.studio.approved = None
            }
            if self
                .studio
                .last
                .is_some_and(|v| v.elapsed().as_secs() >= 900)
                && !self.studio.busy()
            {
                self.studio.drop_shot(w, cx);
                if self.studio_open() {
                    self.studio_back(w, cx)
                }
                if self.edits.contains_key(&Field::Caption) {
                    self.set(Field::Caption, "", w, cx)
                }
                self.say("截图已闲置 15 分钟，本机临时草稿已清理");
                cx.notify()
            }
        }
    }
    fn install_render(
        &mut self,
        job: Edit,
        result: Fallible<pixels::Output>,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let out = result?;
        let target = job.source.target;
        let shared = self.shared.clone();
        let c = shared.borrow();
        let note = matches!(job.source.origin, From::Note(..));
        let attachment = if let From::Note(id, _) = job.source.origin {
            if job.first
                && (c.b.scope_private(scope(target))
                    || self
                        .pop()
                        .is_none_or(|l| l.target != target || l.what != Sheet::Record(id))
                    || self.context_tab(&c.b).is_none_or(|v| v.target() != target))
            {
                return Err("已离开原笔记，未载入附件".into());
            }
            Some((scope(target), id))
        } else {
            None
        };
        if job.first && !note {
            self.can_shoot(&c, target)?
        }
        let visible = (cfg!(feature = "qa") || w.is_window_active() || note && self.portal.active)
            && self.pop().is_none_or(|l| {
                l.target == target
                    && matches!(
                        l.what,
                        Sheet::Record(_) | Sheet::Studio | Sheet::Tool(Tool::Screenshot)
                    )
            });
        if job.first
            && job.source.origin == From::Box
            && (!visible
                || self.studio.region.is_none()
                || self
                    .context_tab(&c.b)
                    .is_none_or(|t| scope(target) != t.scope()))
        {
            return Err("已离开原图，请回到原格重新框选".into());
        }
        let tiles = out
            .tiles
            .into_iter()
            .map(|(r, img)| (r, raster(img)))
            .collect();
        let image = Arc::new(Paper {
            attachment,
            png: out.png,
            w: out.w,
            h: out.h,
            tiles,
            _memory: out.original.memory.clone(),
        });
        let pin = job.first && job.source.pin;
        let next = Canvas {
            original: out.original,
            image,
            marks: out.marks,
            redo: out.redo,
            source: job.source,
        };
        if !job.first && self.studio.region.is_some() {
            self.studio.region = None
        }
        if job.first
            || self
                .studio
                .shot
                .as_ref()
                .is_none_or(|v| v.image.w != out.w || v.image.h != out.h)
        {
            self.studio.reset_view()
        }
        if let Some(old) = self.studio.shot.replace(next) {
            old.image.release(w, cx)
        }
        self.studio.touch();
        self.studio.saved = None;
        self.studio.note = None;
        self.studio.error.clear();
        if job.first {
            self.studio.weight = 4;
            self.studio.brush = Brush::Mask;
            self.studio.proof = self.portal.active && note;
            self.studio.pending_discard = false;
            self.set(Field::Caption, "", w, cx);
            if visible
                && self
                    .context_tab(&c.b)
                    .is_some_and(|t| t.scope() == scope(target))
            {
                drop(c);
                if pin {
                    return self.create_pin(&mut shared.borrow_mut(), cx);
                }
                self.open_studio(target, w, cx)
            } else {
                self.say("原页面的截图已备好，返回截图面板查看")
            }
        }
        Ok(())
    }
}
