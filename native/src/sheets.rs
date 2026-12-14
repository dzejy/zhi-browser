use crate::{
    model::*,
    navigation::{self},
    paint::*,
    panel::{Panel, Tone},
    prefs::{self, ICONS, SPACE_COLORS, Tool},
    runtime::Core,
    shell::{Cx, Shell},
    ui::*,
};
use zhi_data::{Kind, Scope};
impl Shell {
    pub fn contents(&self, c: &Core, l: &Layer, cx: &Cx) -> Panel {
        let mut out = Panel::named(l.what.name());
        let m = &mut out;
        let b = &c.b;
        let p = &b.prefs;
        let scope = Scope {
            workspace: l.target.workspace,
            environment: l.target.environment,
        };
        let _current = b.tab(l.target.tab);
        let query = self.text(Field::Query, cx).trim().to_lowercase();
        match &l.what {
            Sheet::Center(v) => self.center_contents(c, l, m, cx, *v),
            Sheet::Notes(view) => self.memo_panel(c, l, m, *view, cx),
            Sheet::Interactions | Sheet::Stroke(_) | Sheet::DragImage => {
                self.interactions_panel(c, l, m)
            }
            Sheet::Collections(view) => self.collections_panel(c, l, m, view, cx),
            Sheet::SearchPreferences => self.lookup_options(c, m, scope),
            Sheet::Keyboard | Sheet::KeyEdit(_) => self.keys_panel(c, l, m, cx),
            Sheet::Global(i) => {
                let label = crate::shortcuts::CATALOG
                    .get(*i)
                    .map_or("浏览器操作", |v| v.1);
                if let Ok(tab) = b.resolve(l.target) {
                    m.label(format!(
                        "{} · {}",
                        b.env(tab.environment).unwrap().name,
                        tab.display()
                    ));
                    m.explain(format!("在这个浏览器页面上执行「{label}」"), Tone::Normal);
                    m.keys([
                        ("取消", Intent::Dismiss, true),
                        (
                            "继续",
                            Intent::Binding(crate::shortcuts::KeyAction::Fire(*i)),
                            false,
                        ),
                    ]);
                } else {
                    m.status("原网页已变化，快捷操作已取消", Tone::Warn);
                    m.key("返回", Intent::Dismiss)
                }
            }
            Sheet::Map(id) => self.map_panel(c, *id, m),
            Sheet::Create | Sheet::Space(_) => {
                let create = l.what == Sheet::Create;
                m.input(Field::Name);
                let icons = ICONS
                    .iter()
                    .enumerate()
                    .map(|(i, s)| {
                        (
                            s.to_string(),
                            Intent::Pick(Pick::Icon(i)),
                            self.draft.icon == i,
                        )
                    })
                    .collect();
                m.chips(icons, 5);
                m.palette(
                    SPACE_COLORS
                        .iter()
                        .enumerate()
                        .map(|(i, &s)| {
                            (
                                format!("颜色 {}", i + 1),
                                solid(s),
                                Intent::Pick(Pick::Color(i)),
                                self.draft.color == i,
                            )
                        })
                        .collect(),
                );
                if create {
                    let identity = self.draft.identity.unwrap_or(NewIdentity::Independent);
                    m.section("浏览环境");
                    m.keys([
                        (
                            "独立环境",
                            Intent::Pick(Pick::Identity(NewIdentity::Independent)),
                            identity == NewIdentity::Independent,
                        ),
                        (
                            "临时环境",
                            Intent::Pick(Pick::Identity(NewIdentity::Temporary)),
                            identity == NewIdentity::Temporary,
                        ),
                        (
                            "明确共享",
                            Intent::Pick(Pick::Identity(NewIdentity::Share(
                                b.space(self.ws).unwrap().environment,
                            ))),
                            matches!(identity, NewIdentity::Share(_)),
                        ),
                    ]);
                    if matches!(identity, NewIdentity::Share(_)) {
                        m.status("共享站点登录、权限与网络线路", Tone::Warn);
                        let choices = b
                            .environments
                            .iter()
                            .filter(|e| !e.private)
                            .map(|e| {
                                (
                                    b.identity_label(e.id),
                                    Intent::Pick(Pick::Identity(NewIdentity::Share(e.id))),
                                    identity == NewIdentity::Share(e.id),
                                )
                            })
                            .collect();
                        m.chips(choices, 3);
                    } else {
                        m.label(if identity == NewIdentity::Temporary {
                            "关闭后不保留网页资料，线路独立"
                        } else {
                            "登录、站点数据与固定线路相互独立"
                        });
                        m.input(Field::Line)
                    }
                    m.action("新建工作区", Intent::Create);
                } else if let Sheet::Space(id) = l.what {
                    m.action("保存工作区", Intent::SaveSpace(id));
                    if let Some(space) = b.space(id) {
                        let env = b.env(space.environment).unwrap();
                        m.button(
                            "◇",
                            b.identity_label(env.id),
                            env.label(),
                            Intent::Show(Sheet::Route(env.id)),
                        );
                        m.keys([
                            ("向左移动", Intent::MoveSpace(id, -1), false),
                            ("向右移动", Intent::MoveSpace(id, 1), false),
                        ]);
                        m.button("↗", "移到独立窗口", "", Intent::SpaceWindow(id));
                        m.button(
                            "▣",
                            "复制安全配置",
                            "新独立身份",
                            Intent::SpaceOp(crate::spaces::Op::DuplicateSpace(id)),
                        );
                        m.button(
                            "☾",
                            "休眠空闲页",
                            "双重核对",
                            Intent::SpaceOp(crate::spaces::Op::Hibernate(id)),
                        );
                        m.line();
                        m.danger(
                            "移除工作区…",
                            Intent::Show(Sheet::Confirm(Confirm::RemoveSpace(id))),
                        )
                    }
                }
            }
            Sheet::Catalog(_) | Sheet::Engine => self.catalog_panel(c, l, m, cx),
            Sheet::ExternalFile(path) => {
                m.explain(path, Tone::Normal);
                m.explain("只读预览本机文件，不执行文档中的脚本，也不加载外部资源。网页归档只显示 HTML 主体。",Tone::Subtle);
                m.keys([
                    ("取消", Intent::Dismiss, true),
                    ("预览", Intent::PreviewFile, false),
                ])
            }
            Sheet::Spaces | Sheet::External(_) => {
                let ext = matches!(l.what, Sheet::External(_));
                if let Sheet::External(u) = &l.what {
                    m.status(navigation::host(u), Tone::Accent);
                    m.explain("该链接可能使用不同登录，选定环境后才会联网。", Tone::Subtle)
                } else {
                    m.input(Field::Query)
                }
                for w in &b.workspaces {
                    let Some(e) = b.env(w.environment) else {
                        continue;
                    };
                    if ext && e.private
                        || !ext && !b.project_label(w.id).to_lowercase().contains(&query)
                    {
                        continue;
                    }
                    m.button(
                        &w.icon,
                        b.project_label(w.id),
                        format!("{} · {}", b.identity_label(e.id), e.label()),
                        if ext {
                            Intent::OpenExternal(w.id)
                        } else {
                            Intent::Space(w.id)
                        },
                    )
                }
                if !ext && !b.recycled.is_empty() {
                    m.section("已移除的工作区");
                    for item in &b.recycled {
                        if item.workspace.name.to_lowercase().contains(&query) {
                            m.button(
                                "↶",
                                &item.workspace.name,
                                format!("恢复 {} 页", item.tabs.len()),
                                Intent::RestoreSpace(item.workspace.id),
                            )
                        }
                    }
                }
            }
            Sheet::Tab(id) => {
                if let Some(t) = b.tab(*id) {
                    let k = t.id;
                    let a = |op| Intent::Tab(k, op);
                    m.status(t.display(), Tone::Accent);
                    m.keys([
                        ("复制标签", a(TabAction::Duplicate), false),
                        ("保护", a(TabAction::Protect), t.protected),
                        ("休眠", a(TabAction::Sleep), t.act.life == Life::Sleeping),
                    ]);
                    m.keys([
                        (
                            "常驻",
                            a(TabAction::Pin(Tier::Favorite)),
                            t.tier == Tier::Favorite,
                        ),
                        (
                            "固定",
                            a(TabAction::Pin(Tier::Pinned)),
                            t.tier == Tier::Pinned,
                        ),
                        (
                            "今天",
                            a(TabAction::Pin(Tier::Today)),
                            t.tier == Tier::Today,
                        ),
                    ]);
                    m.button(
                        "▤",
                        "分组、图标与起点",
                        "",
                        Intent::Show(Sheet::Collections(crate::spaces::TabSection::Properties(k))),
                    );
                    m.button(
                        "↗",
                        "移到工作区或窗口",
                        "",
                        Intent::Show(Sheet::Collections(crate::spaces::TabSection::Destinations(
                            vec![k],
                        ))),
                    );
                    m.keys([
                        ("多选", a(TabAction::Select), b.selected.contains(&k)),
                        (
                            "已选操作",
                            Intent::Show(Sheet::Collections(crate::spaces::TabSection::Selected)),
                            false,
                        ),
                    ]);
                    m.input(Field::Title);
                    m.action("重命名", a(TabAction::Rename));
                    if !t.internal() {
                        self.lab_context(c, t.target(), m);
                        m.button("◇", "与当前页分屏", "", a(TabAction::ToSplit));
                        m.button(
                            "♫",
                            if t.act.muted {
                                "取消静音"
                            } else {
                                "静音"
                            },
                            "",
                            a(TabAction::Mute),
                        );
                        m.keys([
                            ("复制链接", a(TabAction::Copy), false),
                            ("去跟踪参数后复制", a(TabAction::LinkClean), false),
                        ]);
                        if t.act.life == Life::Live && b.current(self.ws).is_some_and(|v| v.id == k)
                        {
                            m.keys([
                                ("后退", a(TabAction::Back), false),
                                ("前进", a(TabAction::Forward), false),
                                ("刷新", a(TabAction::Reload), false),
                            ])
                        }
                        m.keys([
                            ("保存网页", a(TabAction::Save), false),
                            ("查看源代码", a(TabAction::Source), false),
                        ]);
                        if b.current(self.ws).is_some_and(|v| v.id == k) {
                            m.keys([
                                ("打印", Intent::Tool(Tool::Print), false),
                                ("开发者工具", Intent::Tool(Tool::Dev), false),
                            ])
                        }
                        if !t.start.is_empty() {
                            m.button("↶", "回到固定起点", "", a(TabAction::Reset))
                        }
                    }
                    if t.source.is_some() {
                        m.button("←", "返回出发页", "", a(TabAction::Return))
                    }
                    m.keys([
                        ("关闭左侧", a(TabAction::CloseLeft), false),
                        ("关闭右侧", a(TabAction::CloseRight), false),
                    ]);
                    m.keys([
                        ("关闭其他", a(TabAction::CloseOthers), false),
                        ("清理重复", a(TabAction::CloseSame), false),
                    ]);
                    m.button("▤", "归档标签", "", a(TabAction::Archive));
                    m.danger("关闭标签", Intent::Close(k))
                }
            }
            Sheet::Home => {
                m.tool(Tool::Style);
                m.tool(Tool::Theme);
                m.section("风雪与构图");
                let p = b.look(self.ws);
                m.toggle("暂停降雪", p.paused, Intent::Flip(Flag::SnowPause));
                m.button(
                    "❄",
                    "雪量",
                    ["关闭", "小雪", "中雪", "大雪"][p.snow as usize],
                    Intent::Flip(Flag::SnowLevel),
                );
                m.button(
                    "❅",
                    "积雪模式",
                    ["关闭积雪", "自动融化", "持续堆积"][p.banks as usize],
                    Intent::Flip(Flag::Banks),
                );
                m.toggle(
                    "显示时钟",
                    b.layout(self.ws).show_clock,
                    Intent::Flip(Flag::Clock),
                );
                m.toggle(
                    "显示导航",
                    b.layout(self.ws).show_links,
                    Intent::Flip(Flag::Links),
                );
                m.button(
                    "✎",
                    "整理导航",
                    "拖动可排序",
                    Intent::Show(Sheet::HomeLinks),
                );
                m.toggle(
                    "导航链接在新标签打开",
                    b.prefs.quick_new,
                    Intent::Directory(crate::directory::Op::Choose(!b.prefs.quick_new)),
                );
                if !self.home.undo.is_empty() {
                    m.key("撤销上一次导航修改", Intent::UndoLinks)
                }
                m.button(
                    "◎",
                    "搜索与建议",
                    c.b.engine(l.target.workspace).1,
                    Intent::Show(Sheet::SearchPreferences),
                );
                m.tool(Tool::Layout)
            }
            Sheet::HomeLinks
            | Sheet::Group(_)
            | Sheet::Category(_)
            | Sheet::Link(..)
            | Sheet::MoveLink(..) => self.directory_panel(c, l, m, cx),
            Sheet::Tool(Tool::Proxy) | Sheet::Route(_) => self.network_panel(c, l, m, cx),
            Sheet::Identity(id) => {
                if let Some(t) = b.tab(*id) {
                    m.title = navigation::host(&t.url);
                    let env = b.env(t.environment).unwrap();
                    m.label(if t.url.starts_with("https:") {
                        "HTTPS 请求"
                    } else {
                        "HTTP 明文连接"
                    });
                    m.button(
                        "◇",
                        b.identity_label(env.id),
                        env.label(),
                        Intent::Show(Sheet::Route(env.id)),
                    );
                    m.tool(Tool::Privacy);
                    m.tool(Tool::Filter);
                }
            }
            Sheet::Permission(tab, request) => {
                m.explain(self.feedback.clone().unwrap_or_default(), Tone::Warn);
                m.paragraph(
                    "内核可能记住此来源的权限。可在隐私中心检查和重置，关闭或超时会取消请求。",
                );
                m.keys([
                    ("取消", Intent::PagePermission(*tab, *request, false), true),
                    (
                        "允许此来源",
                        Intent::PagePermission(*tab, *request, true),
                        false,
                    ),
                ])
            }
            Sheet::MenuItem(_) | Sheet::Decor(_) => self.design_panel(c, l, m, cx),
            Sheet::Confirm(what) => {
                let message=match what{
                    Confirm::KeyReset=>"应用内组合键恢复为 5.0 默认，关闭所有系统绑定。".into(),
                    Confirm::CloseLens(_)=>"查阅页含未保存输入、媒体、传输或活动任务。转为标签可以保留现场。确认关闭会结束此页。".into(),
                    Confirm::Close(_)=>"关闭此页会结束当前网页，未提交的输入或进行中的操作可能丢失。".into(),
                    Confirm::RemoveSpace(id)=>{
                        let total=b.in_space(*id).count();
                        let count=b.in_space(*id).filter(|t|!b.private(t.id)&&t.durable()).count();
                        format!("将移除工作区及其中 {total} 个标签。{count} 个普通页面可从工作区列表恢复。其余临时页无法恢复。分片下载暂停，网页引擎下载取消，已保存文件、独立资料和普通站点环境保留。")
                    }
                    Confirm::ResetStats=>"即将清空当前资料的操作、耗时和内存汇总。不会关闭统计开关，也不会删除已单独导出的报告。".into(),
                    Confirm::ClearHistory=>"仅清理当前工作区与环境的历史，保留书签和笔记。".into(),
                    Confirm::ResetDirectory=>format!("替换 {} 个分类中的 {} 条导航和图标，恢复本版本默认导航。搜索设置、书签、账号及工作区不变。本窗口可撤销。",p.categories.len(),p.categories.iter().map(|g|g.links.len()).sum::<usize>()),
                    Confirm::RemoveGroup(i)=>format!("将移除分类及 {} 条链接。",p.categories.get(*i).map_or(0,|v|v.links.len())),
                    Confirm::Exit=>format!("关闭将结束此窗口的网页授权。{}未保存的输入可能丢失。",if c.boxes.len()==1&&c.ongoing()>0{format!("还有 {} 项任务或下载，继续退出会中断它们。",c.ongoing())}else{String::new()}),
                    _=>"此操作将移除所选项目，确认后生效。".into()
                };
                m.explain(message, Tone::Warn);
                if matches!(what, Confirm::CloseLens(_)) {
                    m.key(
                        "转为标签并保留",
                        Intent::SpaceOp(crate::spaces::Op::Promote),
                    )
                }
                m.line();
                m.keys([
                    ("取消", Intent::Dismiss, true),
                    ("确认继续", Intent::Accept(what.clone()), false),
                ])
            }
            Sheet::Record(_) | Sheet::Study(_) => self.local_panel(c, l, m, cx),
            Sheet::Tool(t) => self.tool_contents(c, l, *t, m, cx),
            _ => m.tool(Tool::Menu),
        }
        for row in &mut out.rows {
            if let crate::panel::Row::Button(_, _, key, Intent::Tool(t), _, _) = row
                && key == t.shortcut()
            {
                *key = p.shortcuts.tool_key(*t);
            }
        }
        out
    }

    fn tool_contents(&self, c: &Core, l: &Layer, t: Tool, m: &mut Panel, cx: &Cx) {
        use Tool::*;
        let b = &c.b;
        let p = &b.prefs;
        let ws = b.space(self.ws).unwrap();
        let page = b.tab(l.target.tab);
        let scope = Scope {
            workspace: l.target.workspace,
            environment: l.target.environment,
        };
        let query = self.text(Field::Query, cx).trim().to_lowercase();
        let layout = b.layout(self.ws);
        match t {
            Screenshot => self.screen_panel(c, l, m),
            Ai | Tasks | Rules | Translate => self.lab_panel(c, l, m, cx, t),
            Downloads | Sniff | Import => self.transfer_panel(c, l, m, cx, t),
            Privacy | Media | Scripts | Extensions | Filter | Passwords => {
                self.site_panel(c, l, m, cx, t)
            }
            Windows | WebPanel => self.window_panel(c, l, m, t),
            Agent => self.agent_panel(c, l, m),
            Menu | More | Command => {
                if t == Command {
                    m.input(Field::Query)
                }
                if t == Menu {
                    self.menu_start(c, l, m)
                }
                let tools = if t == More {
                    let mut all = self.chrome.overflow.clone();
                    all.extend_from_slice(&layout.more);
                    for k in prefs::all_tools() {
                        if k != More
                            && !all.contains(&k)
                            && !layout.hidden.contains(&k)
                            && !layout.title.contains(&k)
                            && !layout.left.contains(&k)
                            && !layout.right.contains(&k)
                        {
                            all.push(k)
                        }
                    }
                    all
                } else {
                    let mut seq = vec![
                        Bookmarks, History, Downloads, Ai, Note, Proxy, Split, Tasks, Agent,
                        Settings, Layout, Theme, Style, Help, Import,
                    ];
                    for k in prefs::all_tools() {
                        if !seq.contains(&k) && k != t && k != Menu {
                            seq.push(k)
                        }
                    }
                    seq
                };
                for k in tools {
                    if t == Command
                        && !format!("{} {} {k:?}", k.label(), k.shortcut())
                            .to_lowercase()
                            .contains(&query)
                    {
                        continue;
                    }
                    if t == Command && m.primary.is_none() {
                        m.primary = Some(Intent::Tool(k))
                    }
                    if t == More && layout.pinned.contains(&k) {
                        m.button(k.icon(), k.label(), "已固定 · 放宽后显示", Intent::Tool(k))
                    } else {
                        m.tool(k)
                    }
                }
                if t == Command {
                    self.records(m, t, scope)
                }
            }
            Style => {
                let lumen = b.look(self.ws).style == prefs::Style::Lumen;
                m.section("炫   Lumen");
                m.paragraph("彩色立体按键、磨砂透景和流光。卡片各自成景，时分秒并重。");
                m.key(
                    if lumen {
                        "✓  正在使用炫"
                    } else {
                        "应用炫"
                    },
                    if lumen {
                        Intent::Dismiss
                    } else {
                        Intent::Pick(Pick::Style)
                    },
                );
                m.section("雅   Elegant");
                m.paragraph("分段按键、细列线与轻字形，目录连贯展开，雪量独立控制。");
                m.key(
                    if !lumen {
                        "✓  正在使用雅"
                    } else {
                        "应用雅"
                    },
                    if !lumen {
                        Intent::Dismiss
                    } else {
                        Intent::Pick(Pick::Style)
                    },
                );
                m.label("切换保留身份、布局、雪景及进行中的任务");
                m.tool(Theme)
            }
            Theme | Layout => self.design_panel(c, l, m, cx),
            Settings => self.settings_panel(c, l, m, cx),
            Tabs => self.tabs_panel(c, l, m, &query),
            Split => {
                if !ws.split.is_empty() {
                    m.keys([
                        ("交换", Intent::Swap, false),
                        ("切换方向", Intent::SplitDirection, false),
                        ("退出分屏", Intent::Unpair, false),
                    ]);
                }
                let mut chosen = b
                    .tabs
                    .iter()
                    .filter(|t| {
                        t.transient.is_none() && self.draft.marks.contains(&t.id) && !t.internal()
                    })
                    .map(|t| t.id)
                    .collect::<Vec<_>>();
                if ws.split.is_empty() {
                    chosen.sort_by_key(|v| *v != l.target.tab);
                } else {
                    chosen.sort_by_key(|v| {
                        ws.split.iter().position(|id| id == v).unwrap_or(usize::MAX)
                    });
                }
                m.label(format!(
                    "已选 {} / 4 · 选择 2 至 4 个网页，保留各自身份和线路",
                    chosen.len()
                ));
                let grid = chosen.len() == 4;
                m.keys([
                    (
                        if grid {
                            "四格 · 横向"
                        } else {
                            "左右对照"
                        },
                        Intent::Pair(chosen.clone(), false),
                        true,
                    ),
                    (
                        if grid {
                            "四格 · 纵向"
                        } else {
                            "上下对照"
                        },
                        Intent::Pair(chosen, true),
                        false,
                    ),
                ]);
                for t in b.tabs.iter().filter(|v| {
                    v.transient.is_none()
                        && !v.internal()
                        && b.space(v.workspace).is_some_and(|s| s.window == self.id)
                }) {
                    m.toggle(
                        &format!("{} · {}", b.env(t.environment).unwrap().name, t.display()),
                        self.draft.marks.contains(&t.id),
                        Intent::SplitToggle(t.id),
                    )
                }
            }
            Quick => {
                m.input(Field::Flash);
                m.action(
                    &format!("用{}搜索 · 新标签打开", b.engine(l.target.workspace).1),
                    Intent::Submit(Field::Flash),
                );
                m.explain("Shift + Enter 临时查阅，Esc 收起快查。", Tone::Subtle);
            }
            Find => {
                m.input(Field::Find);
                m.toggle("区分大小写", l.mode == 1, Intent::FindCase);
                if let Some((i, n)) = self.draft.results {
                    m.badge = format!("{i} / {n}")
                }
                m.keys([
                    ("上一处", Intent::Find(false), false),
                    ("下一处", Intent::Find(true), true),
                ]);
                m.primary = Some(Intent::Find(true))
            }
            Note | Library | History | Bookmarks => {
                if b.scope_private(scope) {
                    m.status("无痕环境不会读取或写入常规资料", Tone::Warn);
                    return;
                }
                if t == Note {
                    if let Some(tab) = page {
                        m.label(format!("来源  ·  {}", tab.display()))
                    }
                    m.input(crate::library::memo(l.target));
                    if b.resolve(l.target).is_ok() {
                        m.keys([
                            ("保存网页选段", Intent::Excerpt, false),
                            ("保存笔记", Intent::SaveNote, true),
                        ]);
                        m.primary = Some(Intent::SaveNote)
                    } else {
                        m.key(
                            "保留到独立笔记",
                            Intent::Show(Sheet::Notes(crate::notebook::View::Edit(
                                crate::library::memo(l.target),
                            ))),
                        )
                    }
                    m.label("回车换行  ·  Ctrl+S 保存");
                    self.draft_summary(scope, m, cx);
                } else {
                    m.input(Field::Query)
                }
                if matches!(t, History | Library) {
                    m.button(
                        "≡",
                        "管理资料与排除站点",
                        "清理预览",
                        crate::transfer::manage(),
                    )
                }
                if t == History {
                    m.danger(
                        "清理此环境的历史…",
                        Intent::Show(Sheet::Confirm(Confirm::ClearHistory)),
                    )
                }
                if t == Bookmarks {
                    m.tool(Star)
                }
                if t == Library {
                    m.keys([
                        ("笔记", Intent::Tool(Note), false),
                        ("工作现场", Intent::Tool(Time), false),
                        ("导入", Intent::Tool(Import), false),
                    ])
                }
                if matches!(t, Note | Library) {
                    self.local_toolbar(l, m)
                }
                self.records(m, t, scope)
            }
            Star => {
                m.input(Field::Title);
                m.input(Field::Url);
                m.input(Field::Folder);
                m.action("加入书签栏", Intent::SaveStar)
            }
            Read => self.reading_panel(c, l, m),
            Time => {
                m.explain(
                    "记录出发页后浏览引用。暂放时保留已存在的标签、媒体和未保存表单。",
                    Tone::Subtle,
                );
                if let Some(trail) = self.checkpoints.get(&self.ws)
                    && let Some(root) = b.tab(trail.root.tab)
                {
                    m.status(format!("出发页  ·  {}", root.display()), Tone::Accent)
                }
                if self.parking.is_some() {
                    m.status("正在等待本机写入，原页面均保留", Tone::Subtle)
                } else {
                    m.keys([
                        ("记录出发页", Intent::Checkpoint, false),
                        ("暂放并返回", Intent::Park, true),
                    ])
                }
                m.button("▣", "另存整个工作区现场", "", Intent::SaveSession);
                for page in b.archive.iter().filter(|t| t.workspace == self.ws) {
                    m.button("↶", page.display(), "恢复归档", Intent::Archive(page.id))
                }
                for s in b.sessions.iter().filter(|s| s.workspace == self.ws) {
                    m.section(format!("{}  ·  {} 页", s.name, s.entries.len()));
                    m.keys([
                        ("继续", Intent::Resume(s.id, false), true),
                        ("打开副本", Intent::Resume(s.id, true), false),
                        (
                            "移除",
                            Intent::Show(Sheet::Confirm(Confirm::DeleteSession(s.id))),
                            false,
                        ),
                    ])
                }
            }
            Performance => self.performance_panel(c, l, m),
            Help => {
                m.section(crate::PRODUCT);
                m.label(format!(
                    "{}   ·   Windows x64   ·   CEF 158",
                    crate::VERSION
                ));
                m.label("浏览器界面使用 Rust 与 GPUI");
                m.label("Ctrl+L 地址栏   Ctrl+T 新标签   Ctrl+W 关闭");
                m.label("Ctrl+K 命令   Alt+1–9 工作区   Alt+Y 炫雅切换");
                m.tool(Command);
                m.tool(Performance);
                m.section("本机与版本");
                m.button(
                    "◷",
                    "本地统计",
                    if p.local_stats { "开" } else { "关" },
                    crate::center::show(crate::center::View::Statistics),
                );
                m.button(
                    "◇",
                    "诊断、更新与版本",
                    "本地",
                    crate::center::show(crate::center::View::Diagnostics),
                );
                m.button(
                    "§",
                    "组件与许可",
                    "",
                    crate::center::show(crate::center::View::Licenses),
                )
            }
            command => {
                m.action(command.label(), Intent::Tool(command));
                m.label("快捷动作 · 应用到当前选中的标签")
            }
        }
    }
    fn records(&self, m: &mut Panel, t: Tool, scope: Scope) {
        if self.draft.loading {
            m.label("正在读取本机资料…");
            return;
        }
        let rows = self
            .draft
            .rows
            .iter()
            .filter(|r| r.scope == scope)
            .filter(|r| {
                t != Tool::Note || matches!(r.kind, Kind::Note | Kind::Excerpt | Kind::Source)
            })
            .collect::<Vec<_>>();
        if rows.is_empty() {
            m.label("这个范围内暂无记录");
            return;
        }
        m.section(format!("最近资料  ·  {} 项", rows.len()));
        for r in rows {
            let direct = matches!(r.kind, Kind::Bookmark | Kind::History);
            let note = if direct {
                navigation::host(&r.url)
            } else {
                r.body.chars().take(30).collect()
            };
            let hint = match r.kind {
                Kind::History => "◴",
                Kind::Note => "笔",
                Kind::Excerpt => "摘",
                Kind::Bookmark => "★",
                _ => "◇",
            };
            m.button(
                hint,
                &r.title,
                note,
                if direct {
                    Intent::Visit(r.id)
                } else {
                    Intent::RecordOpen(r.id)
                },
            );
            if direct && matches!(t, Tool::History | Tool::Bookmarks) {
                m.button("⋯", "管理此项", &r.folder, Intent::RecordOpen(r.id))
            }
        }
    }
}
