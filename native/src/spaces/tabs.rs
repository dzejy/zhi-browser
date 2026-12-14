//! Tab groups are projections of the canonical page list. A preview records
//! both the document identity and the actual URL (including same-document
//! changes). No batch holds a row index or clones a live engine capability.
use super::*;
mod tree;
pub use tree::Branch;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TabSection {
    Selected,
    Today,
    Destinations(Vec<Id>),
    Properties(Id),
    Recent,
    Favorites,
    App(Id),
    Archive,
    Review(Batch, Vec<Stamp>),
    Folder(Branch),
}
impl TabSection {
    pub fn title(&self) -> &'static str {
        match self {
            Self::Selected => "多选标签",
            Self::Today => "整理今天",
            Self::Destinations(_) => "移到工作区",
            Self::Properties(_) => "固定与分组",
            Self::Recent => "最近访问",
            Self::App(_) => "常驻应用预览",
            Self::Favorites => "常驻应用",
            Self::Archive => "手动与自动归档",
            Self::Review(..) => "核对标签操作",
            Self::Folder(_) => "标签组",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Batch {
    Mute(bool),
    Sleep,
    Archive,
    Close,
    Move {
        ws: Id,
        window: Id,
        environment: Id,
        revision: Id,
    },
    Folder,
}
impl Batch {
    fn label(self) -> &'static str {
        match self {
            Self::Mute(true) => "整组静音",
            Self::Mute(false) => "取消静音",
            Self::Sleep => "休眠",
            Self::Archive => "归档",
            Self::Close => "关闭",
            Self::Move { .. } => "移动或重开",
            Self::Folder => "调整分组",
        }
    }
}
#[derive(Clone, PartialEq, Eq)]
pub struct Stamp {
    scope: Target,
    url: String,
    excluded: Option<String>,
}
impl std::fmt::Debug for Stamp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "tab({})", self.scope.tab)
    }
}
impl Stamp {
    fn new(tab: &Tab) -> Self {
        Self {
            scope: tab.target(),
            url: tab.url.clone(),
            excluded: None,
        }
    }
    fn resolve<'a>(&self, b: &'a Browser) -> Fallible<&'a Tab> {
        b.resolve(self.scope).and_then(|t| {
            if t.url == self.url && t.transient.is_none() {
                Ok(t)
            } else {
                Err("预览后页面已变化".into())
            }
        })
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GroupOp {
    Fold(String),
    Smart(String, bool),
    Filter(String),
    ReviewPull(Target, String, bool),
    FolderSave(Branch, Vec<Id>),
    Order(Branch, bool),
    Mark(Vec<Id>, bool),
    Plan(Batch, Vec<Id>),
    Commit,
    Save(Id),
    Home(Id),
    Follow(Id),
    Favorite(Id),
    Jump(Id),
    Reopen(Id),
    Unarchive(Id),
    Step(Id, bool),
    Pair(Vec<Id>),
    MultiTo(Vec<Id>, Id),
    ShiftRange(Id),
    SplitDrop(Id, bool, bool),
    Resort(Vec<Id>, Id),
    SetIdle(Id, u32),
    SetArchive(Id, u32),
}
fn group(v: GroupOp) -> Intent {
    key(Op::Group(v))
}
fn open(v: TabSection) -> Intent {
    Intent::Show(Sheet::Collections(v))
}
fn folder(raw: &str) -> Fallible<String> {
    let val = raw.trim();
    if val.is_empty() {
        return Ok(String::new());
    }
    let parts = val.split('/').map(str::trim).collect::<Vec<_>>();
    if parts.len() > 6
        || parts.iter().any(|s| {
            s.is_empty()
                || s.chars().count() > 38
                || s.contains(['\\', '\r', '\n'])
                || matches!(*s, "." | "..")
        })
    {
        return Err("用 / 分隔文件夹，最多 6 层，每层 1 到 38 字".into());
    }
    Ok(parts.join("/"))
}
fn usable(t: &Tab, b: &Browser, dest: Id) -> bool {
    !b.private(t.id)
        && !t.internal()
        && !t.act.non_replayable
        && !t.act.dirty
        && !t.act.loading
        && (!t.live() || t.act.get_document && t.act.activity_seen)
        && t.durable()
        && navigation::public_link(&t.url).is_some()
        && b.env(dest).is_some_and(|e| !e.private)
}
fn reason(c: &Core, page: &Stamp, kind: Batch) -> Fallible {
    if let Some(msg) = &page.excluded {
        return Err(msg.clone());
    }
    let t = page.resolve(&c.b)?;
    if c.discarding(t.id) || t.act.life == Life::Closing {
        return Err("正在回收".into());
    }
    if c.b.private(t.id) {
        return Err("无痕页仅可单独操作".into());
    }
    if c.lab_holds(t.id)
        || c.control.active(t.id)
        || t.act.controlled
        || t.act.captures > 0
        || t.act.transferring
    {
        return Err("有授权或正在执行任务".into());
    }
    if !matches!(kind, Batch::Mute(_) | Batch::Folder)
        && c.b.workspaces.iter().any(|s| s.split.contains(&t.id))
    {
        return Err("分屏中".into());
    }
    match kind {
        Batch::Sleep => c.b.safe_to_sleep(t.id),
        Batch::Archive | Batch::Close => {
            if !t.can_park() {
                return Err(t.keep_reason().unwrap_or("无法安全恢复").into());
            }
            if t.live() && !t.act.get_document {
                return Err("不可重放".into());
            }
            Ok(())
        }
        Batch::Mute(_) if t.internal() || !t.live() => Err("页面未运行".into()),
        Batch::Move {
            ws,
            window,
            environment,
            revision,
        } => {
            if c.b
                .space(ws)
                .is_none_or(|s| s.window != window || s.environment != environment)
                || c.b
                    .env(environment)
                    .is_none_or(|e| e.revision != revision || e.private)
            {
                return Err("目的地或线路已变化".into());
            }
            if t.workspace == ws {
                return Err("已在该工作区".into());
            }
            if t.environment != environment && !usable(t, &c.b, environment) {
                return Err("不转移表单、特殊地址、查询或凭据".into());
            }
            Ok(())
        }
        _ => Ok(()),
    }
}
impl Browser {
    /// Same-environment moves only mutate the owner. Preserve scroll history,
    /// form state, media and cookies in the existing browser instance.
    fn move_same(&mut self, id: Id, dest: Id) -> Fallible {
        let t = self.tab(id).ok_or("标签已关闭")?;
        if self.private(id)
            || t.transient.is_some()
            || self
                .space(dest)
                .is_none_or(|s| s.environment != t.environment)
            || self.workspaces.iter().any(|s| s.split.contains(&id))
        {
            return Err("此页面需要单独核对移动方式".into());
        }
        let from = t.workspace;
        if from == dest {
            return Ok(());
        }
        let next = self
            .in_space(from)
            .filter(|t| t.id != id)
            .max_by_key(|t| t.last_used)
            .map(|v| v.id);
        let fallback = match next {
            Some(k) => k,
            None => self.open(from, HOME, None, false, false)?,
        };
        if self.space(from).is_some_and(|s| s.active == id) {
            self.focus_in(from, fallback)?
        }
        let t = self.tab_mut(id).unwrap();
        t.workspace = dest;
        t.source = None;
        t.island = None;
        for p in &mut self.tabs {
            if p.source == Some(id) && p.workspace != dest {
                p.source = None
            }
        }
        self.generation += 1;
        Ok(())
    }
    fn reorder_set(&mut self, ids: &[Id], to: Id) -> Fallible {
        let t = self.tab(to).ok_or("放置位置已失效")?;
        let selected = ids.iter().copied().collect::<HashSet<_>>();
        if ids.is_empty() || selected.contains(&to) {
            return Ok(());
        }
        if ids.iter().any(|&id| {
            self.tab(id).is_none_or(|v| {
                v.tier != t.tier || v.workspace != t.workspace || v.transient.is_some()
            })
        }) {
            return Err("在同一固定分组中拖动，或选择工作区移动".into());
        }
        let after = self.tabs.iter().position(|v| v.id == to)
            > self.tabs.iter().position(|v| selected.contains(&v.id));
        let (moving, mut remain): (Vec<_>, Vec<_>) = std::mem::take(&mut self.tabs)
            .into_iter()
            .partition(|t| selected.contains(&t.id));
        let i = remain.iter().position(|v| v.id == to).unwrap() + usize::from(after);
        remain.splice(i..i, moving);
        self.tabs = remain;
        self.generation += 1;
        Ok(())
    }
}
impl Shell {
    pub fn selected_tabs(&self, b: &Browser, fallback: Id) -> Vec<Id> {
        if fallback != 0 && !b.selected.contains(&fallback) {
            return vec![fallback];
        }
        b.in_space(self.ws)
            .filter(|v| b.selected.contains(&v.id))
            .map(|v| v.id)
            .collect()
    }
    pub fn cycle_tabs(&mut self, c: &Core, current: Id, prior: bool, recent: bool) -> Intent {
        let mut list = c.b.in_space(self.ws).collect::<Vec<_>>();
        let n = list.len();
        if n < 2 {
            return Intent::None;
        }
        if recent {
            let cursor = self.surfaces.mru.as_ref().filter(|(time, tabs, i)| {
                time.elapsed().as_millis() < 1400
                    && tabs.get(*i) == Some(&current)
                    && tabs.len() == n
                    && tabs.iter().all(|&id| {
                        c.b.tab(id)
                            .is_some_and(|v| v.workspace == self.ws && v.transient.is_none())
                    })
            });
            let (ids, i) = if let Some((_, ids, i)) = cursor {
                (ids.clone(), *i)
            } else {
                list.sort_by_key(|v| (v.id != current, std::cmp::Reverse(v.last_used)));
                (list.into_iter().map(|v| v.id).collect(), 0)
            };
            let index = if prior { (i + n - 1) % n } else { (i + 1) % n };
            let id = ids[index];
            self.surfaces.mru = Some((Instant::now(), ids, index));
            return group(GroupOp::Jump(id));
        }
        list.sort_by_key(|t| t.tier);
        let i = list.iter().position(|t| t.id == current).unwrap_or(0);
        group(GroupOp::Jump(
            list[if prior { (i + n - 1) % n } else { (i + 1) % n }].id,
        ))
    }
    fn tab_rows(&self, c: &Core, m: &mut Panel, list: &[&Tab], with_controls: bool) {
        for t in list {
            let id = t.id;
            let active = c.b.space(self.ws).is_some_and(|s| s.active == id);
            let status = t
                .keep_reason()
                .or_else(|| (t.act.life == Life::Sleeping).then_some("休眠中"))
                .unwrap_or("");
            let marker = if c.b.selected.contains(&id) {
                "☑"
            } else if active {
                "✓"
            } else if !t.glyph.is_empty() {
                &t.glyph
            } else {
                "·"
            };
            m.button(marker, t.display(), status, group(GroupOp::Jump(id)));
            if with_controls {
                m.keys([
                    (
                        "勾选",
                        group(GroupOp::Mark(vec![id], !c.b.selected.contains(&id))),
                        c.b.selected.contains(&id),
                    ),
                    ("详情", Intent::Show(Sheet::Tab(id)), false),
                    ("分组", open(TabSection::Properties(id)), false),
                ]);
            }
        }
    }
    pub fn tabs_panel(&self, c: &Core, l: &Layer, m: &mut Panel, query: &str) {
        let b = &c.b;
        m.input(Field::Query);
        let count = self.selected_tabs(b, 0).len();
        m.keys([
            ("整理今天", open(TabSection::Today), false),
            (
                &format!("已选 {count}"),
                open(TabSection::Selected),
                count > 0,
            ),
            ("最近访问", open(TabSection::Recent), false),
        ]);
        m.keys([
            ("常驻应用", open(TabSection::Favorites), false),
            ("归档与休眠", open(TabSection::Archive), false),
        ]);
        let private = b.private(l.target.tab);
        self.folder_tree(c, m, l, query, private);
        if private {
            return;
        }
        let mut heading = false;
        for t in b
            .closed
            .iter()
            .filter(|t| {
                t.workspace == l.target.workspace
                    && t.environment == l.target.environment
                    && format!("{} {}", t.display(), t.url)
                        .to_lowercase()
                        .contains(query)
            })
            .take(48)
        {
            if !heading {
                heading = true;
                m.section("最近关闭")
            }
            m.button(
                "↻",
                t.display(),
                navigation::host(&t.url),
                group(GroupOp::Reopen(t.id)),
            )
        }
    }
    fn batch_actions(&self, m: &mut Panel, ids: Vec<Id>) {
        let do_it = |kind| group(GroupOp::Plan(kind, ids.clone()));
        if ids.is_empty() {
            m.label("Ctrl 点选标签，可用 Shift 连选");
            return;
        }
        m.status(format!("{} 个标签", ids.len()), Tone::Accent);
        m.keys([
            ("静音", do_it(Batch::Mute(true)), false),
            ("取消静音", do_it(Batch::Mute(false)), false),
            ("并排", group(GroupOp::Pair(ids.clone())), false),
        ]);
        m.keys([
            ("休眠", do_it(Batch::Sleep), false),
            ("归档", do_it(Batch::Archive), false),
            ("关闭", do_it(Batch::Close), false),
        ]);
        m.keys([
            ("分组", do_it(Batch::Folder), false),
            ("移动", open(TabSection::Destinations(ids.clone())), false),
            ("取消选择", key(Op::RemoveAll), false),
        ]);
    }
    pub fn collections_panel(
        &self,
        c: &Core,
        l: &Layer,
        m: &mut Panel,
        view: &TabSection,
        _cx: &Cx,
    ) {
        let b = &c.b;
        let rows = b
            .in_space(self.ws)
            .filter(|v| !b.private(v.id))
            .collect::<Vec<_>>();
        match view {
            TabSection::Properties(id) => {
                let Some(t) = b.tab(*id).filter(|t| t.target() == l.target) else {
                    m.status("文档已变化，请重新打开", Tone::Warn);
                    return;
                };
                m.status(t.display(), Tone::Accent);
                m.label("自定义标题，留空沿用网页标题");
                m.input(Field::Title);
                m.label("图标文字或符号");
                m.input(Field::Tag);
                m.label("分组路径，用 / 建立子文件夹");
                m.input(Field::Folder);
                m.action("保存", group(GroupOp::Save(*id)));
                m.keys([
                    ("前移", group(GroupOp::Step(*id, true)), false),
                    ("后移", group(GroupOp::Step(*id, false)), false),
                ]);
                if t.tier != Tier::Today {
                    m.section("固定起点");
                    m.explain(&t.start, Tone::Subtle);
                    m.keys([
                        ("归位", Intent::Tab(*id, TabAction::Reset), false),
                        ("以当前页为起点", group(GroupOp::Home(*id)), false),
                    ]);
                }
                if t.tier == Tier::Favorite {
                    m.toggle(
                        "在其他工作区跟随当前身份打开",
                        t.follows,
                        group(GroupOp::Follow(*id)),
                    );
                    m.explain("开启后，其他工作区会显示这个应用的名称与公开起点，按各自身份查找或新建实例。",Tone::Subtle)
                }
            }
            TabSection::App(id) => self.app_preview(c, *id, m),
            TabSection::Favorites => {
                if b.private(l.target.tab) {
                    m.label("无痕页不使用其他身份的应用");
                    return;
                }
                for t in b.tabs.iter().filter(|v| {
                    v.transient.is_none() && v.tier == Tier::Favorite && !b.private(v.id)
                }) {
                    let owner = b.space(t.workspace).unwrap();
                    if !t.follows && owner.id != self.ws {
                        m.button(
                            "↗",
                            format!("返回 {} 的常驻应用", owner.name),
                            "回原工作区",
                            group(GroupOp::Favorite(t.id)),
                        )
                    } else {
                        m.button(
                            if t.glyph.is_empty() { "◆" } else { &t.glyph },
                            t.display(),
                            if t.follows {
                                "跟随身份"
                            } else {
                                &owner.name
                            },
                            group(GroupOp::Favorite(t.id)),
                        )
                    }
                    if owner.id == self.ws
                        && b.current(self.ws)
                            .is_some_and(|p| p.environment == t.environment)
                    {
                        m.key("本站最近标签", open(TabSection::App(t.id)))
                    }
                }
                m.label("右键标签设为常驻，可指定独立起点。")
            }
            TabSection::Today | TabSection::Selected | TabSection::Folder(_) => {
                let list = rows
                    .iter()
                    .copied()
                    .filter(|v| match view {
                        TabSection::Selected => b.selected.contains(&v.id),
                        TabSection::Folder(k) => k.owns(v, b),
                        _ => v.tier == Tier::Today,
                    })
                    .collect::<Vec<_>>();
                let ids = list.iter().map(|t| t.id).collect::<Vec<_>>();
                if let TabSection::Folder(g) = view
                    && !g.path.is_empty()
                {
                    m.section(format!("{} · 含子文件夹共 {} 页", g.path, ids.len()));
                    m.label("完整路径与图标 · 保存后同步调整下方所有页面");
                    m.input(Field::Folder);
                    m.input(Field::Tag);
                    m.keys([
                        (
                            "保存修改",
                            group(GroupOp::FolderSave(g.clone(), ids.clone())),
                            true,
                        ),
                        ("移到最前", group(GroupOp::Order(g.clone(), true)), false),
                        ("恢复顺序", group(GroupOp::Order(g.clone(), false)), false),
                    ]);
                }
                if *view == TabSection::Today {
                    m.explain(
                        "预览后再操作。固定、使用中、有输入或任务的页面会保留。",
                        Tone::Subtle,
                    )
                }
                self.batch_actions(m, ids.clone());
                if *view == TabSection::Selected {
                    m.key(
                        "选择本区全部普通标签",
                        group(GroupOp::Mark(rows.iter().map(|v| v.id).collect(), true)),
                    )
                } else {
                    m.key("整组选中", group(GroupOp::Mark(ids, true)))
                }
                self.tab_rows(
                    c,
                    m,
                    if *view == TabSection::Selected {
                        &rows
                    } else {
                        &list
                    },
                    true,
                )
            }
            TabSection::Recent => {
                let mut entries = rows;
                entries.sort_by_key(|t| std::cmp::Reverse(t.last_used));
                m.toggle(
                    "Ctrl + Tab 按最近使用顺序",
                    b.prefs.hands.old_order,
                    key(Op::Toggle(8)),
                );
                self.tab_rows(c, m, &entries, false)
            }
            TabSection::Destinations(ids) => {
                m.label("同一身份移动原页，其他身份仅核对可重新打开的网址");
                for dest in &b.workspaces {
                    let Some(env) = b.env(dest.environment).filter(|e| !e.private) else {
                        continue;
                    };
                    if ids
                        .iter()
                        .all(|&i| b.tab(i).is_none_or(|t| t.workspace == dest.id))
                    {
                        continue;
                    }
                    m.button(
                        &dest.icon,
                        &dest.name,
                        format!("{} · 窗口 {}", env.name, dest.window),
                        group(GroupOp::MultiTo(ids.clone(), dest.id)),
                    )
                }
                m.button(
                    "＋",
                    "分离当前工作区",
                    "独立窗口",
                    Intent::SpaceWindow(self.ws),
                );
                m.key("新建工作区", Intent::Show(Sheet::Create))
            }
            TabSection::Archive => {
                let Some(space) = b.space(self.ws) else {
                    return;
                };
                let idle = space.idle_minutes.unwrap_or(b.prefs.idle_minutes);
                let archive = space.archive_hours.unwrap_or(b.prefs.archive_hours);
                m.explain("仅在此工作区生效。休眠保留标签，归档从列表移到下方。未启用的项目不会自动执行。",Tone::Subtle);
                m.section("空闲后休眠");
                m.chips(
                    [
                        (0, "关闭"),
                        (15, "15 分"),
                        (30, "30 分"),
                        (60, "1 小时"),
                        (180, "3 小时"),
                    ]
                    .into_iter()
                    .map(|(n, s)| (s.into(), group(GroupOp::SetIdle(self.ws, n)), idle == n))
                    .collect(),
                    3,
                );
                m.section("自动归档");
                m.chips(
                    [
                        (0, "关闭"),
                        (12, "12 小时"),
                        (24, "1 天"),
                        (72, "3 天"),
                        (168, "7 天"),
                    ]
                    .into_iter()
                    .map(|(n, s)| {
                        (
                            s.into(),
                            group(GroupOp::SetArchive(self.ws, n)),
                            archive == n,
                        )
                    })
                    .collect(),
                    3,
                );
                m.section("已归档");
                for t in b
                    .archive
                    .iter()
                    .filter(|v| v.workspace == self.ws && v.environment == l.target.environment)
                {
                    m.button(
                        "↻",
                        t.display(),
                        navigation::host(&t.url),
                        group(GroupOp::Unarchive(t.id)),
                    )
                }
            }
            TabSection::Review(batch, items) => {
                m.section(batch.label());
                if let Batch::Move {
                    ws, environment, ..
                } = *batch
                    && let (Some(space), Some(env)) = (b.space(ws), b.env(environment))
                {
                    m.status(
                        format!("{} · {} · {}", space.name, env.name, env.label()),
                        Tone::Accent,
                    );
                    m.explain("同身份移动原页。其他身份只重新打开列出的普通网址，保留原页，不携带表单、账号、请求头或授权。",Tone::Subtle)
                }
                if *batch == Batch::Folder {
                    m.label("分组路径。留空移到顶层");
                    m.input(Field::Folder)
                }
                let mut count = 0;
                for item in items {
                    match reason(c, item, *batch) {
                        Err(e) => m.status(
                            format!(
                                "保留 · {} · {e}",
                                b.tab(item.scope.tab).map_or("已关闭", Tab::display)
                            ),
                            Tone::Warn,
                        ),
                        Ok(()) => {
                            count += 1;
                            let t = b.tab(item.scope.tab).unwrap();
                            let cross = matches!(batch,Batch::Move{environment,..}if *environment!=t.environment);
                            if cross {
                                m.explain(format!("重开 · {}", t.url), Tone::Normal)
                            } else {
                                m.label(format!("{}  ·  {}", batch.label(), t.display()))
                            }
                        }
                    }
                }
                if count > 0 {
                    m.action(
                        &format!("确认{} {count} 页", batch.label()),
                        group(GroupOp::Commit),
                    )
                }
                m.key("取消", Intent::Dismiss)
            }
        }
    }

    pub fn preview_group(
        &mut self,
        c: &mut Core,
        ids: Vec<Id>,
        batch: Batch,
        r: Rect,
        d: u8,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        if !self.surfaces.form.main() {
            return Err("先返回标签所在的主窗口".into());
        }
        let mut seen = HashSet::new();
        let items = ids
            .into_iter()
            .filter(|&id| seen.insert(id))
            .filter_map(|id| c.b.tab(id))
            .filter(|t| {
                t.transient.is_none() && c.b.space(t.workspace).is_some_and(|s| s.window == self.id)
            })
            .map(|t| {
                let mut stamp = Stamp::new(t);
                stamp.excluded = reason(c, &stamp, batch).err();
                stamp
            })
            .collect::<Vec<_>>();
        if items.is_empty() {
            return Err("未找到可操作的标签".into());
        }
        if batch == Batch::Folder {
            self.set(Field::Folder, "", w, cx)
        }
        self.show(
            c,
            Sheet::Collections(TabSection::Review(batch, items)),
            Intent::None,
            r,
            d,
            w,
            cx,
        )
    }
    fn commit_group(&mut self, c: &mut Core, w: &mut Window, cx: &mut Cx) -> Fallible {
        let Sheet::Collections(TabSection::Review(batch, snapshots)) =
            self.pop().ok_or("重新核对操作")?.what.clone()
        else {
            return Err("请重新预览标签".into());
        };
        let assign = if batch == Batch::Folder {
            folder(&self.text(Field::Folder, cx))?
        } else {
            String::new()
        };
        let mut complete = 0;
        let mut skipped = 0;
        let mut last = None;
        let mut error = None;
        for item in snapshots {
            if let Err(e) = reason(c, &item, batch) {
                skipped += 1;
                error = Some(e);
                continue;
            }
            if c.b
                .space(item.scope.workspace)
                .is_none_or(|s| s.window != self.id)
            {
                skipped += 1;
                continue;
            }
            let id = item.scope.tab;
            let result = (|| -> Fallible {
                match batch {
                    Batch::Mute(value) => {
                        c.act(id, if value { Action::Mute } else { Action::Unmute })?
                    }
                    Batch::Sleep => c.sleep(id)?,
                    Batch::Archive => c.archive(id)?,
                    Batch::Close => c.batch_close(id)?,
                    Batch::Folder => c.b.tab_mut(id).unwrap().folder = assign.clone(),
                    Batch::Move {
                        ws, environment, ..
                    } => {
                        if item.scope.environment == environment {
                            c.grant_end(id);
                            c.b.move_same(id, ws)?;
                            last = Some(id)
                        } else {
                            last = Some(c.b.reopen_in(id, ws)?)
                        }
                    }
                }
                Ok(())
            })();
            match result {
                Ok(()) => {
                    complete += 1;
                    c.b.selected.remove(&id);
                }
                Err(e) => {
                    skipped += 1;
                    error = Some(e)
                }
            }
        }
        if complete == 0 {
            return Err(error.unwrap_or_else(|| "均已保留，请重新选择".into()));
        }
        self.stack.clear();
        c.changed();
        if let Some(id) = last {
            self.activate_owned(c, id, w, cx)?
        }
        let verb = if matches!(batch, Batch::Close | Batch::Sleep | Batch::Archive) {
            "提交内核核对"
        } else {
            "已处理"
        };
        self.say(format!("{verb} {complete} 页 · 保留 {skipped} 页"));
        Ok(())
    }
    pub fn group_action(
        &mut self,
        c: &mut Core,
        a: Op,
        r: Rect,
        d: u8,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        use GroupOp::*;
        let task = match a {
            Op::RemoveAll => {
                c.b.selected.clear();
                self.surfaces.last_selected = None;
                c.repaint();
                return Ok(());
            }
            Op::Group(v) => v,
            _ => return Err("原分组已移动".into()),
        };
        match task {
            Filter(q) => {
                if c.b.current(self.ws).is_none_or(|t| c.b.private(t.id))
                    || !c.b.space(self.ws).is_some_and(|s| s.smart.contains(&q))
                {
                    return Err("动态文件夹已变化".into());
                }
                self.set(Field::Query, q, w, cx);
                if let Some(l) = self.stack.last_mut() {
                    l.scroll = 0.;
                }
                cx.notify();
            }
            ReviewPull(source, pr, done) => {
                let t = c.b.resolve(source)?;
                if t.workspace != self.ws
                    || t.transient.is_some()
                    || c.b.private(t.id)
                    || t.act.restricted
                    || c.b
                        .current(self.ws)
                        .is_none_or(|v| v.scope() != t.scope() || c.b.private(v.id))
                    || (done && tree::pull_request(&t.url).as_ref() != Some(&pr))
                {
                    return Err("原项目或页面已变化".into());
                }
                let reviewed = &mut c.b.space_mut(self.ws).ok_or("原工作区已关闭")?.reviewed_pr;
                reviewed.retain(|(env, p)| *env != source.environment || *p != pr);
                if done {
                    reviewed.insert(0, (source.environment, pr));
                    reviewed.truncate(128);
                }
                c.changed()
            }
            Smart(q, save) => {
                if q.is_empty()
                    || q.chars().count() > 64
                    || q.contains(['?', '#', '@', '\n', '\r'])
                    || c.b.current(self.ws).is_none_or(|t| c.b.private(t.id))
                    || q != self.text(Field::Query, cx).trim().to_lowercase()
                {
                    return Err(
                        "请在普通工作区输入 1 至 64 字的搜索词，避免保存凭据或查询参数".into(),
                    );
                }
                let ws = c.b.space_mut(self.ws).ok_or("工作区已关闭")?;
                if save && !ws.smart.contains(&q) {
                    if ws.smart.len() >= 24 {
                        return Err("最多保存 24 个动态文件夹".into());
                    }
                    ws.smart.push(q);
                } else if !save {
                    ws.smart.retain(|s| s != &q);
                }
                self.set(Field::Query, "", w, cx);
                self.say(if save {
                    "已保存动态文件夹，按标题、网址和路径更新"
                } else {
                    "已移除动态文件夹，页面不变"
                });
                c.changed()
            }
            FolderSave(g, ref ids) => {
                if self.ws != g.ws
                    || self
                        .pop()
                        .is_none_or(|l| l.what != Sheet::Collections(TabSection::Folder(g.clone())))
                    || !c
                        .b
                        .in_space(self.ws)
                        .filter(|t| g.owns(t, &c.b))
                        .map(|t| t.id)
                        .eq(ids.iter().copied())
                {
                    return Err("目录成员变化，请重新核对".into());
                }
                let count = g.rename(
                    &mut c.b,
                    &self.text(Field::Folder, cx),
                    &self.text(Field::Tag, cx),
                )?;
                self.stack.pop();
                self.say(format!("已更新 {count} 页的分组"));
                c.changed()
            }
            Order(g, first) => {
                let key = g.key();
                let ws =
                    c.b.space_mut(self.ws)
                        .filter(|s| s.id == g.ws)
                        .ok_or("工作区已变化")?;
                ws.folder_order.retain(|v| v != &key);
                if first {
                    ws.folder_order.insert(0, key);
                }
                self.stack.pop();
                c.changed()
            }
            Fold(name) => {
                if !self.surfaces.collapse.insert((self.ws, name.clone())) {
                    self.surfaces.collapse.remove(&(self.ws, name));
                }
            }
            Mark(ids, value) => {
                for id in ids {
                    if !c
                        .b
                        .tab(id)
                        .is_some_and(|t| t.workspace == self.ws && t.transient.is_none())
                    {
                        continue;
                    }
                    if value {
                        c.b.selected.insert(id);
                        self.surfaces.last_selected = Some(id)
                    } else {
                        c.b.selected.remove(&id);
                    }
                }
                c.repaint()
            }
            ShiftRange(id) => {
                let mut list = c.b.in_space(self.ws).collect::<Vec<_>>();
                list.sort_by_key(|v| v.tier);
                let origin = self
                    .surfaces
                    .last_selected
                    .or_else(|| c.b.current(self.ws).map(|v| v.id));
                let at = list.iter().position(|v| v.id == id).ok_or("标签已关闭")?;
                let root = list.iter().position(|v| Some(v.id) == origin).unwrap_or(at);
                let ids = list[at.min(root)..=at.max(root)]
                    .iter()
                    .map(|v| v.id)
                    .collect::<Vec<_>>();
                c.b.selected.extend(ids);
                c.repaint()
            }
            Plan(kind, ids) => return self.preview_group(c, ids, kind, r, d, w, cx),
            MultiTo(ids, ws) => {
                let dest = c.b.space(ws).ok_or("目标工作区已消失")?;
                let environment = dest.environment;
                let window = dest.window;
                let revision = c.b.env(environment).ok_or("环境已关闭")?.revision;
                return self.preview_group(
                    c,
                    ids,
                    Batch::Move {
                        ws,
                        window,
                        environment,
                        revision,
                    },
                    r,
                    d,
                    w,
                    cx,
                );
            }
            Commit => return self.commit_group(c, w, cx),
            Save(id) | Home(id) | Follow(id) => {
                let layer = self
                    .pop()
                    .filter(|v| v.what == Sheet::Collections(TabSection::Properties(id)))
                    .ok_or("请重新打开标签设置")?;
                let t = c.b.resolve(layer.target)?;
                if !self.permits_target(c, layer.target) || t.id != id || c.b.private(id) {
                    return Err("请在原普通标签上更改".into());
                }
                let t = c.b.tab_mut(id).unwrap();
                match task {
                    Save(_) => {
                        let path = folder(&self.text(Field::Folder, cx))?;
                        let glyph = self.text(Field::Tag, cx);
                        t.folder = path;
                        t.glyph = glyph
                            .trim()
                            .chars()
                            .filter(|c| !c.is_control())
                            .take(2)
                            .collect();
                        t.label = self
                            .text(Field::Title, cx)
                            .trim()
                            .chars()
                            .take(128)
                            .collect();
                        self.stack.clear()
                    }
                    Home(_) => {
                        if t.tier == Tier::Today
                            || !t.durable()
                            || t.act.loading
                            || t.act.dirty
                            || t.follows && navigation::public_link(&t.url).is_none()
                        {
                            return Err("当前网址不能作为这个固定标签的起点".into());
                        }
                        t.start = t.url.clone();
                        self.say("已更新固定起点");
                    }
                    _ => {
                        if t.tier != Tier::Favorite
                            || !t.follows && navigation::public_link(&t.start).is_none()
                        {
                            return Err("仅允许使用无查询和临时凭据的常驻起点".into());
                        }
                        t.follows = !t.follows
                    }
                }
                c.changed()
            }
            Favorite(id) => {
                let t =
                    c.b.tab(id)
                        .filter(|t| t.tier == Tier::Favorite && t.transient.is_none())
                        .ok_or("常驻应用已移除")?;
                let current = c.b.current(self.ws).ok_or("工作区已变更")?;
                if c.b.private(id) || c.b.private(current.id) {
                    return Err("无痕与普通身份分开使用".into());
                }
                let env = current.environment;
                if !t.follows || t.environment == env {
                    return self.activate_owned(c, id, w, cx);
                }
                let start = navigation::public_link(&t.start).ok_or("常驻应用起点不是公开地址")?;
                let existing =
                    c.b.in_space(self.ws)
                        .find(|v| v.environment == env && (v.start == start || v.url == start))
                        .map(|v| v.id);
                let source = current.id;
                let target = match existing {
                    Some(k) => k,
                    None => c.b.open(self.ws, &start, Some(source), false, true)?,
                };
                return self.activate_owned(c, target, w, cx);
            }
            Jump(id) => {
                if c.discarding(id) {
                    return Err("正在核对回收条件".into());
                }
                if self.surfaces.overlay() {
                    return Err("请先收回查阅层".into());
                }
                if let Some(l) = &mut self.surfaces.lens {
                    l.active = false
                }
                if c.b.space(self.ws).is_some_and(|s| s.split.contains(&id)) {
                    c.b.focus_in(self.ws, id)?;
                    self.stack.clear();
                    self.to_page = Some(id);
                    self.for_shell(w, cx);
                    c.changed()
                } else {
                    return self.activate_owned(c, id, w, cx);
                }
            }
            Reopen(id) => {
                let i =
                    c.b.closed
                        .iter()
                        .position(|t| t.id == id)
                        .ok_or("该标签已恢复")?;
                return self.execute(c, Intent::Reopen(i), r, d, w, cx);
            }
            Unarchive(id) => return self.execute(c, Intent::Archive(id), r, d, w, cx),
            Step(id, left) => {
                let t = c.b.tab(id).ok_or("标签已关闭")?;
                let items =
                    c.b.in_space(t.workspace)
                        .filter(|v| v.tier == t.tier)
                        .map(|v| v.id)
                        .collect::<Vec<_>>();
                let i = items.iter().position(|&v| v == id).ok_or("分组已移动")?;
                let other = if left {
                    i.saturating_sub(1)
                } else {
                    (i + 1).min(items.len() - 1)
                };
                c.b.reorder(id, items[other])?;
                c.changed()
            }
            Resort(ids, to) => {
                c.b.reorder_set(&ids, to)?;
                c.changed()
            }
            Pair(ids) => return self.execute(c, Intent::Pair(ids, false), r, d, w, cx),
            SplitDrop(id, stacked, first) => {
                let active = c.b.current(self.ws).ok_or("标签已关闭")?.id;
                let list = if first {
                    vec![id, active]
                } else {
                    vec![active, id]
                };
                return self.execute(c, Intent::Pair(list, stacked), r, d, w, cx);
            }
            SetIdle(id, n) | SetArchive(id, n) => {
                let ws =
                    c.b.space_mut(id)
                        .filter(|v| v.window == self.id)
                        .ok_or("工作区已变化")?;
                if matches!(task, SetIdle(..)) {
                    ws.idle_minutes = Some(n)
                } else {
                    ws.archive_hours = Some(n)
                }
                c.changed()
            }
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_move_keeps_the_instance_only_in_one_identity() {
        let mut b = Browser::default();
        let page = b
            .open(1, "https://one.test/about", None, false, true)
            .unwrap();
        let dest = b
            .space_create("same", NewIdentity::Share(1), String::new())
            .unwrap();
        let blocked = b
            .space_create("diff", NewIdentity::Independent, String::new())
            .unwrap();
        b.tab_mut(page).unwrap().act.dirty = true;
        assert!(b.move_same(page, blocked).is_err());
        assert!(b.reopen_in(page, blocked).is_err());
        b.move_same(page, dest).unwrap();
        assert!(b.tab(page).unwrap().act.dirty);
        assert_ne!(b.current(1).unwrap().id, page);
        b.tab_mut(page).unwrap().act.dirty = false;
        let new = b.reopen_in(page, blocked).unwrap();
        assert_ne!(new, page);
        assert_ne!(
            b.tab(page).unwrap().environment,
            b.tab(new).unwrap().environment
        );
        assert_eq!(b.tab(page).unwrap().workspace, dest);
    }
    #[test]
    fn cross_replay_does_not_corrupt_or_transfer_private_data() {
        let mut b = Browser::default();
        let ws = b
            .space_create("other", NewIdentity::Independent, String::new())
            .unwrap();
        let id = b
            .open(1, "https://one.test/?token=a", None, false, true)
            .unwrap();
        assert!(b.reopen_in(id, ws).is_err());
        let x = Stamp::new(b.tab(id).unwrap());
        b.tab_mut(id).unwrap().url = "https://one.test/next".into();
        assert!(x.resolve(&b).is_err());
        assert!(!format!("{x:?}").contains("token"));
    }
    #[test]
    fn folders_multi_select_and_adjacent_open() {
        assert_eq!(folder(" 甲 / 乙 / 资料 ").unwrap(), "甲/乙/资料");
        assert!(folder("甲//乙").is_err());
        let mut b = Browser::default();
        b.prefs.hands.new_adjacent = true;
        let a = b.open(1, HOME, Some(1), false, false).unwrap();
        let b2 = b.open(1, HOME, Some(1), false, false).unwrap();
        assert_eq!(b.tabs[1].id, b2);
        b.reorder_set(&[b2, a], 1).unwrap();
        assert_eq!(b.tabs[0].id, b2);
        assert_eq!(b.tabs[1].id, a);
        b.tab_mut(1).unwrap().tier = Tier::Pinned;
        assert!(b.reorder_set(&[a], 1).is_err());
    }
}
