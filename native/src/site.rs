//! Exact-target privacy, site adaptations and media controls shared by both skins.
mod actions;
mod addon;
mod advanced;
pub(crate) mod companion;
mod crx;
mod files;
mod media;
#[cfg(test)]
mod media_tests;
mod offers;
mod panel;
mod privacy;
mod rules;
mod runtime;
mod store;
#[cfg(test)]
mod tests;
mod theme;
mod vault;

use crate::{
    model::{Fallible, Id, now},
    panel::{Panel, Tone},
    prefs::{Style, Tool},
    runtime::{ActionRef, Core, Notice, Purpose, flag, number, string},
    shell::{Cx, Shell},
    ui::{Field, Intent, Layer},
};
use gpui::Window;
use rules::{Bundle, Filter, Installed, Kind};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::Path,
    thread::JoinHandle,
    time::{Duration, Instant},
};
use store::{Book, Destination, Look, Playback};
use zhi_engine::{
    Action, Command, Event, PageAction, Player, SiteSetting, SiteSettingChange, SiteSettingValue,
};
use zhi_intelligence::Target;

pub fn hint(field: u8) -> &'static str {
    match field {
        0 => "拦截域名，用空格分开",
        1 => "名称",
        2 => "单行用户脚本",
        3 => "CSS 样式",
        4 => "本机 .js 或 .css 文件",
        5 => "例如 .sidebar 或 #banner",
        6 => "例外网站，用空格分开",
        7 => "本机域名列表文件",
        8 => "解包目录、manifest.json 或 CRX",
        9 => "试算资源域名，如 cdn.example.org",
        10 => "本机显示名，例如工作账号",
        11 => "登录账号",
        12 => "密码",
        _ => "输入内容",
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    #[default]
    Main,
    Add,
    Review,
    Item(Id),
    Look,
    DarkMode,
    Manage,
    Inventory,
    Permissions,
    Access(usize),
    Accounts(usize),
    EditFilter,
    Service(u8),
    Acquire(u8),
    EnableSaved(u8),
    Source(Id),
    Code(Option<Id>, usize, usize),
    Vault(Option<Id>),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Critical {
    Offer(Id, usize),
    Clear {
        cookies: bool,
        cache: bool,
    },
    Remove(Id),
    Install,
    OpenAddon(Id, bool),
    Network(Id, [u8; 32], bool),
    SetPermission(SiteSettingChange),
    Rollback(Id),
    Authorize {
        item: Id,
        script: bool,
        always: bool,
    },
    Revoke(Id),
    RevokeOrigin(Id, [u8; 32], bool),
    RevokeSite,
    ResetSite,
    ClearStore(Id),
    ThirdParty(bool),
    SaveAccount,
    Fill(Id),
    DeleteAccount(Id),
    ForgetAccount(Id, [u8; 32]),
    PromptAgain([u8; 32]),
    ClearCurrent {
        cookies: bool,
    },
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Task {
    Service(u8, bool),
    ServiceSite(u8, String),
    StopService(u8, u32),
    EnableSaved(u8),
    DisableNative(u8),
    NativePanel(u8, bool),
    Measure,
    CheckPermissions,
    ThemeColor(bool, Option<usize>),
    ThemeImage(Option<usize>),
    PreviewTheme,
    Seal,
    Go(View),
    Ask(Critical),
    Approve(Id),
    Reject,
    Reload,
    Import,
    Choose(u8),
    Inline(bool),
    Update(Id),
    ToggleFilter,
    ToggleException,
    PauseFilter,
    ProbeFilter,
    SaveFilter,
    ReadFilter,
    UndoFilter,
    Example,
    BlockPrompts,
    Language,
    Playback(Player),
    Adjust(i16, i16),
    Speed(u16),
    Remember,
    SaveMedia,
    MarkMedia,
    ResumeMedia,
    ForgetMedia,
    QuietToday,
    Follow,
    Mute,
    Pip,
    Tune(i16, i16),
    Pick,
    Preview,
    Hide,
    Restore(usize),
    ResetLook,
    SaveLook,
    DarkPage,
    DarkDefault,
    DarkSite(Option<bool>),
    Adopt,
    IgnorePick,
    CopyHash(Id),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SiteAction {
    Apply(Target, Tool, Task),
}
impl Task {
    // A lookup surface can share a normal Chromium session with the parent.
    // Its lifetime does not authorize a new site grant or persistent write.
    fn lookup_allowed(&self, tool: Tool) -> bool {
        match tool {
            Tool::Privacy => matches!(self, Self::CheckPermissions),
            Tool::Media => matches!(
                self,
                Self::Playback(_)
                    | Self::Adjust(..)
                    | Self::Speed(_)
                    | Self::ResumeMedia
                    | Self::Mute
                    | Self::Pip
            ),
            _ => false,
        }
    }
}
fn intent(target: Target, tool: Tool, task: Task) -> Intent {
    Intent::Site(SiteAction::Apply(target, tool, task))
}

#[derive(Default)]
struct Frame {
    credential: Option<vault::Entry>,
    view: View,
    origin: Option<String>,
    proposal: Option<(Id, u64, Critical)>,
    incoming: Option<Bundle>,
    theme: Option<Box<theme::Offer>>,
    updating: Option<(Id, u64)>,
    look: Look,
    initial_filter: Option<Filter>,
    probe: Option<String>,
    initial_look: Option<Look>,
    drafts: HashMap<u8, String>,
}
#[derive(Default)]
pub struct SiteWindow {
    home_panel: Option<(Target, u8, Option<(zhi_engine::Viewport, bool)>)>,
    io: Option<(Id, Target, Tool)>,
    epoch: Id,
    frames: HashMap<(Target, Tool), Frame>,
    visible: Option<(Target, Tool)>,
}

#[derive(Clone)]
enum Saved {
    Plain,
    RemoveAccount(Id),
    Filter,
    Privacy,
    Script(Target, Id, bool),
    Dark(Target),
    Storage,
}
struct Saving {
    job: JoinHandle<Fallible<(Destination, Book)>>,
    window: Id,
    env: Id,
    after: Saved,
    message: String,
}
#[derive(Default)]
struct Live {
    offers: Vec<offers::Offer>,
    visit: u64,
    dark_manual: bool,
    applied: Option<Look>,
    // Only a successful response for this exact preview may enable Save.
    // Late acknowledgements cannot unlock a later failed or stale draft.
    look_ticket: Option<Id>,
    blocked: usize,
    hosts: VecDeque<String>,
    permission: String,
    settings: Option<privacy::Snapshot>,
    media: Playback,
    player: media::State,
    active: bool,
    pip: bool,
    captions: bool,
    media_seen: bool,
    visible: Option<bool>,
    auto_applied: bool,
    pick: Option<String>,
    // One document may have playing media, a script and a permission
    // query at once. A late response belongs only in the originating tool.
    results: HashMap<Tool, (String, bool)>,
}
impl Live {
    fn verified_look(&self, draft: &Look) -> bool {
        self.look_ticket.is_none() && self.applied.as_ref() == Some(draft)
    }
    fn acknowledge_look(&mut self, key: Id, missing: Option<u64>) -> bool {
        if self.look_ticket != Some(key) || missing != Some(0) {
            return false;
        }
        self.look_ticket = None;
        true
    }
}
enum ResultKind {
    Dark(bool),
    Fill,
    Permissions {
        origin: String,
        change: Option<SiteSettingChange>,
    },
    ClearCurrent,
    Pdf,
    Script {
        item: Id,
        binding: offers::Binding,
        hash: String,
        base: String,
        origin: String,
        script: bool,
    },
    Playback,
    MediaMark([u8; 32]),
    Inspect,
    Look,
    Pick,
    Pip,
}
struct Pending {
    window: Id,
    target: Target,
    kind: ResultKind,
    manual: bool,
    since: Instant,
}
enum Deferred {
    Dark,
    Script {
        item: Id,
        script: bool,
        generation: u64,
        version: String,
        address: [u8; 32],
    },
    Appearance(Look),
    Playback(Playback),
    Pip(bool),
}
struct Waiting {
    at: Instant,
    target: Target,
    origin: String,
    task: Deferred,
}
struct StorageUpdate {
    manual: Option<Id>,
    env: Id,
    item: Id,
    hash: String,
    base: String,
    origin: String,
    value: Value,
}
#[derive(Default)]
pub struct Sites {
    services: companion::Windows,
    addons: HashMap<Id, addon::Session>,
    inventory: HashMap<Id, privacy::Inventory>,
    chooser: Option<files::Chooser>,
    previews: HashMap<Id, (Id, Instant)>,
    book: Book,
    destination: Option<Destination>,
    locked: Option<String>,
    saving: Option<Saving>,
    live: HashMap<Target, Live>,
    sent: HashSet<(Target, Id, bool, String)>,
    pending_addresses: HashMap<Target, [u8; 32]>,
    pending: HashMap<Id, Pending>,
    later: VecDeque<Waiting>,
    stores: VecDeque<StorageUpdate>,
    paused: HashSet<Id>,
    feedback: HashMap<Id, String>,
    clearing: HashMap<Id, (Id, Id, Instant)>,
    last_tick: Option<Instant>,
    privacy_state: HashMap<Id, (bool, String)>,
    permissions: HashMap<(Id, Id), (Target, String)>,
}
impl Sites {
    pub fn open(root: &Path) -> Self {
        match Destination::load(root) {
            Ok((dest, book)) => Self {
                book,
                destination: Some(dest),
                ..Self::default()
            },
            Err(e) => Self {
                locked: Some(e),
                ..Self::default()
            },
        }
    }
    fn live_mut(&mut self, t: Target) -> &mut Live {
        self.live.entry(t).or_default()
    }
    fn clear_document(&mut self, tab: Id) {
        self.live.retain(|t, _| t.tab != tab);
        self.sent.retain(|(t, _, _, _)| t.tab != tab);
        self.pending_addresses.retain(|t, _| t.tab != tab);
        self.later.retain(|w| w.target.tab != tab);
        self.pending.retain(|_, p| p.target.tab != tab);
        self.permissions.retain(|(id, _), _| *id != tab);
    }
    fn schedule(&mut self, target: Target, origin: &str, task: Deferred, ms: u64) {
        if self.later.len() < 512 {
            self.later.push_back(Waiting {
                at: Instant::now() + Duration::from_millis(ms),
                target,
                origin: origin.into(),
                task,
            });
        }
    }
}
fn option_origin(c: &Core, t: Target) -> Option<String> {
    c.b.resolve(t).ok().and_then(|tab| rules::origin(&tab.url))
}
fn web_origin(c: &Core, t: Target) -> Fallible<String> {
    option_origin(c, t).ok_or_else(|| "请先打开普通网页".into())
}
fn normal(c: &Core, env: Id) -> Fallible {
    if !c.b.env(env).is_some_and(|e| !e.private) {
        return Err("临时环境不保存站点授权或个人规则".into());
    }
    Ok(())
}
pub fn permission_label(data: &Value) -> String {
    let bits = number(&data["bits"]);
    let labels: &[(u64, &str)] = if flag(&data["media"]) {
        &[(1, "麦克风"), (2, "摄像头"), (4, "桌面音频"), (8, "屏幕")]
    } else {
        &[
            (1, "增强现实"),
            (1 << 1, "摄像头云台与变焦"),
            (1 << 2, "摄像头"),
            (1 << 3, "共享画面控制"),
            (1 << 4, "剪贴板"),
            (1 << 5, "顶层存储访问"),
            (1 << 6, "磁盘空间"),
            (1 << 7, "本地字体"),
            (1 << 8, "位置"),
            (1 << 9, "手部跟踪"),
            (1 << 10, "身份提供方"),
            (1 << 11, "空闲检测"),
            (1 << 12, "麦克风"),
            (1 << 13, "MIDI 系统消息"),
            (1 << 14, "多文件下载"),
            (1 << 15, "通知"),
            (1 << 16, "键盘锁定"),
            (1 << 17, "指针锁定"),
            (1 << 18, "受保护媒体标识"),
            (1 << 19, "注册协议"),
            (1 << 20, "存储访问"),
            (1 << 21, "虚拟现实"),
            (1 << 22, "安装网页应用"),
            (1 << 23, "窗口管理"),
            (1 << 24, "文件系统"),
            (1 << 25, "本地网络访问"),
            (1 << 26, "局域网"),
            (1 << 27, "本机网络"),
            (1 << 28, "传感器"),
            (1 << 29, "自动登录"),
        ]
    };
    let list = labels
        .iter()
        .filter(|(mask, _)| bits & *mask != 0)
        .map(|(_, s)| *s)
        .collect::<Vec<_>>();
    if list.is_empty() {
        format!("站点请求 {bits}")
    } else {
        list.join("、")
    }
}
