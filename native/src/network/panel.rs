use super::*;
use crate::{
    panel::{Panel, Row, Tone},
    shell::{Cx, Shell},
    ui::{Field, Intent, Layer, Sheet},
};
use gpui::{ClipboardItem, Window};
use zeroize::Zeroizing;

pub fn hint(n: u8) -> &'static str {
    match n {
        0 => "搜索名称、地区或订阅",
        1 => "订阅别名",
        2 => "所选本机 YAML 或 JSON 配置的完整路径",
        3 => "域名或 *.example.com",
        4 => "网址或域名，本地试算",
        5 => "返回 IP 的 HTTPS 服务",
        6 => "健康检查网址，不带查询参数",
        7 => "环境名称",
        8 => "本机 Tor Browser 的 firefox.exe 位置",
        9 => "分组，可选",
        _ => "输入内容",
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    Daily,
    Settings,
    Manual,
    Sources,
    Diagnostics,
    Rules,
    Environments,
    External,
    Why,
    Regions,
    Node(Choice),
    Source(Id),
    Confirm,
    Group(Id),
    Test,
    Tor,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NetAction {
    To(Page),
    Back,
    Filter(u8),
    Region(String),
    Sort,
    Pick(Choice),
    Pin(Choice),
    Apply,
    Retry(Id),
    Cancel,
    Temporary,
    ConfirmAll,
    Isolate,
    NewEnvironment,
    Default(Id),
    Relocate,
    Probe(Option<Choice>),
    RunProbe,
    Endpoint,
    Exit,
    Forget(Choice),
    Import(bool),
    Refresh(Id),
    Enable(Id),
    Daily(Id),
    Rollback(Id),
    Delete(Id),
    Rename(Id),
    NewRule(RouteRule),
    DropRule(usize),
    Up(usize),
    ToggleRules,
    Startup,
    BindExternal(Id),
    DropExternal(usize),
    Try,
    CopyReport,
    SendTor,
}
use NetAction as A;
fn key(a: A) -> Intent {
    Intent::Net(a)
}
fn go(p: Page) -> Intent {
    key(A::To(p))
}
fn line(c: &Choice, id: Id) -> Intent {
    match c {
        Choice::Direct => Intent::ChangeRoute(id, String::new()),
        Choice::Pause => Intent::ChangeRoute(id, "pause".into()),
        Choice::Local(s) => Intent::ChangeRoute(id, s.clone()),
        _ => key(A::Pick(c.clone())),
    }
}
#[derive(Clone, Default)]
pub struct NetWindow {
    env: Id,
    workspace: Id,
    page: Page,
    previous: Vec<(Page, f32)>,
    tab: u8,
    region: String,
    group: Option<Id>,
    order: HashMap<String, u32>,
    sorted: bool,
    temporary: bool,
    candidate: Option<(Choice, u64, Vec<Id>)>,
    testing: Vec<Choice>,
    chosen: Option<Id>,
    trial: String,
    armed: Option<(A, u64)>,
    origin: Option<Target>,
}
#[derive(Clone)]
struct Item {
    choice: Choice,
    name: String,
    provider: String,
    region: String,
    favorite: bool,
}
fn item_set(e: &Environment, c: &Core, n: &NetWindow, query: &str) -> Vec<Item> {
    let matches = |name: &str, region: &str, provider: &str| {
        (n.region.is_empty() || n.region == region)
            && (query.is_empty()
                || name.to_lowercase().contains(query)
                || region.to_lowercase().contains(query)
                || provider.to_lowercase().contains(query))
    };
    let mut rows = vec![];
    if n.group.is_none() {
        for node in &e.nodes {
            if matches(&node.name, "本机", &node.group) {
                rows.push(Item {
                    choice: Choice::Local(node.address.clone()),
                    name: node.name.clone(),
                    provider: node.group.clone(),
                    region: "本机".into(),
                    favorite: node.favorite,
                });
            }
        }
    }
    let members = n
        .group
        .and_then(|id| c.b.network.cluster(id))
        .map(|(_, g)| g.members.iter().copied().collect::<HashSet<_>>());
    for src in c.b.network.available() {
        if n.group.is_some() && members.is_none() {
            break;
        }
        for node in &src.current.nodes {
            if members.as_ref().is_some_and(|m| !m.contains(&node.id))
                || !matches(&node.name, &node.region, &src.name)
            {
                continue;
            }
            rows.push(Item {
                choice: Choice::Node(node.id),
                name: node.name.clone(),
                provider: src.name.clone(),
                region: node.region.clone(),
                favorite: e.binding.favorites.contains(&node.id),
            });
        }
    }
    match n.tab {
        0 => rows.retain(|r| r.favorite),
        1 => {
            rows.retain(|r| e.binding.recent.contains(&r.choice.key()));
            rows.sort_by_key(|r| {
                e.binding
                    .recent
                    .iter()
                    .position(|id| id == &r.choice.key())
                    .unwrap_or(usize::MAX)
            });
        }
        _ => {}
    }
    // Freeze the sort order on an explicit sort click. Arrival of a timed
    // sample only changes that row's trailing value, never the hit target.
    if n.sorted {
        rows.sort_by_key(|r| n.order.get(&r.choice.key()).copied().unwrap_or(u32::MAX))
    }
    rows
}
fn text_time(val: u64) -> String {
    time::OffsetDateTime::from_unix_timestamp((val / 1000) as i64)
        .ok()
        .and_then(|v| {
            v.to_offset(time::UtcOffset::current_local_offset().ok()?)
                .format(time::macros::format_description!(
                    "[month]-[day] [hour]:[minute]:[second]"
                ))
                .ok()
        })
        .unwrap_or_else(|| elapsed(val))
}
fn summary(c: &Core, e: &Environment) -> String {
    let live = c.net.live.get(&e.id);
    let state = c.net.phase(e.id);
    let last = live
        .and_then(|v| v.events.front())
        .map_or_else(|| "无记录".to_string(), |v| text_time(v.0));
    format!(
        "智浏览器 {} · 环境 {} · 版本 {}\n状态 {} · 变更 {}\n{} 个使用中的工作区 · {} 页 · 本机受控实例 {}\n{}",
        crate::VERSION,
        e.id,
        e.revision,
        state.text(),
        last,
        affected(&c.b, e.id).len(),
        c.b.tabs.iter().filter(|t| t.environment == e.id).count(),
        if live.is_some_and(|v| v.health.child.is_some()) {
            "有"
        } else {
            "无"
        },
        if e.ready() {
            "内核已确认配置，未在报告中附加站点、节点或出口"
        } else {
            "未确认联网"
        }
    )
}
fn danger(m: &mut Panel, n: &NetWindow, title: &str, a: A, version: u64) {
    let armed = n
        .armed
        .as_ref()
        .is_some_and(|(prior, v)| prior == &a && (*v == version || a == A::SendTor));
    m.danger(
        &if armed {
            format!("再次点击确认 · {title}")
        } else {
            title.to_owned()
        },
        key(a),
    )
}
impl Shell {
    pub fn network_open(
        &mut self,
        c: &mut Core,
        layer: &mut Layer,
        win: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let env = if let Sheet::Route(id) = layer.what {
            id
        } else {
            layer.target.environment
        };
        let e = c.b.env(env).ok_or("目标环境已移除")?;
        let workspace = self
            .pop()
            .and_then(|l| match l.what {
                Sheet::Space(id) | Sheet::Map(id) => Some(id),
                _ => None,
            })
            .or_else(|| (layer.target.environment == env).then_some(layer.target.workspace))
            .or_else(|| {
                c.b.workspaces
                    .iter()
                    .find(|w| w.environment == env)
                    .map(|w| w.id)
            })
            .unwrap_or(self.ws);
        let origin = if layer.target.environment == env {
            Some(layer.target)
        } else {
            c.b.current(workspace)
                .filter(|t| t.environment == env)
                .map(Tab::target)
        };
        let tab = if e.nodes.iter().any(|v| v.favorite) || !e.binding.favorites.is_empty() {
            0
        } else {
            2
        };
        self.set(Field::Line, "", win, cx);
        self.set(Field::Title, "", win, cx);
        for i in 0..10 {
            let value = match i {
                6 => e.binding.check_url.as_str(),
                7 => e.name.as_str(),
                _ => "",
            };
            self.set(Field::Net(i), value, win, cx);
        }
        self.set(Field::Subscription, "", win, cx);
        layer.network = Some(Box::new(NetWindow {
            env,
            workspace,
            tab,
            origin,
            ..Default::default()
        }));
        c.ensure_network(env);
        Ok(())
    }
    pub fn network_back(&mut self, w: &mut Window, cx: &mut Cx) -> bool {
        let Some(l) = self
            .stack
            .last_mut()
            .or_else(|| self.dock.as_mut().map(|p| &mut p.1))
        else {
            return false;
        };
        let Some(n) = &mut l.network else {
            return false;
        };
        let Some((page, scroll)) = n.previous.pop() else {
            return false;
        };
        n.page = page;
        n.armed = None;
        n.candidate = None;
        n.chosen = None;
        l.scroll = scroll;
        if n.page == Page::Daily {
            n.group = None
        }
        self.clear_secrets(w, cx);
        self.for_shell(w, cx);
        true
    }
    pub fn network_panel(&self, c: &Core, l: &Layer, m: &mut Panel, cx: &Cx) {
        let Some(n) = l.network.as_deref() else {
            m.label("请重新打开线路面板");
            return;
        };
        let Some(e) = c.b.env(n.env) else {
            m.status("原环境已关闭", Tone::Warn);
            return;
        };
        let env = e.id;
        let phase = c.net.phase(env);
        let catalog = &c.b.network;
        let state = c.net.live.get(&env);
        let users = affected(&c.b, env);
        let names = users
            .iter()
            .map(|id| c.b.project_label(*id))
            .collect::<Vec<_>>()
            .join("、");
        let target = n.origin.and_then(|v| c.b.resolve(v).ok());
        let domain = target
            .filter(|t| !t.internal())
            .map(|t| navigation::host(&t.url))
            .unwrap_or_default();
        let primary = catalog.label(e, &e.binding.choice);
        let query = self.text(Field::Net(0), cx).trim().to_lowercase();
        let linked = users.len() > 1;
        let pending = c
            .net
            .pending
            .values()
            .find(|v| v.env == env && !v.stop.stopped());
        m.badge = phase.text().into();
        m.title = match n.page {
            Page::Daily => "环境线路",
            Page::Node(_) => "节点详情",
            Page::Diagnostics => "连接诊断",
            Page::Test => "核对测速范围",
            Page::Settings => "网络管理",
            Page::Confirm => "核对影响",
            Page::Manual => "添加本机线路",
            Page::Sources => "订阅与配置",
            Page::Source(_) => "管理来源",
            Page::Rules => "站点路由",
            Page::Regions => "地区筛选",
            Page::Group(_) => "策略组",
            Page::Environments => "浏览环境",
            Page::Why => "为什么在这里打开",
            Page::External => "外部链接分流",
            Page::Tor => "交接给 Tor Browser",
        }
        .into();
        if n.page != Page::Daily {
            m.button("‹", c.b.identity_label(e.id), "返回上层", key(A::Back))
        }
        if let Some(job) = pending {
            if let OperationKind::Measure { total, done } = job.kind {
                m.progress(done as f32 / total.max(1) as f32, Tone::Accent)
            }
            let title = match job.kind {
                OperationKind::Measure { .. } => "正在测速",
                OperationKind::Import { .. } => "正在拉取并核对节点",
                OperationKind::Exit => "正在检测出口",
            };
            m.button(
                "×",
                format!("{title} · {} 秒", job.started.elapsed().as_secs()),
                "取消",
                key(A::Cancel),
            );
        } else if let Some(v) = c.net.status.get(&env) {
            m.explain(v, Tone::Subtle)
        }
        let confidence = if e.ready() { Tone::Good } else { Tone::Warn };
        let describe = || {
            format!(
                "{}  ·  {}",
                c.b.identity_label(e.id),
                if linked {
                    "共享"
                } else if e.private {
                    "临时"
                } else {
                    "独享"
                }
            )
        };
        let observed = || {
            state
                .and_then(|v| v.health.seen.get(&domain))
                .map_or("未观测到站点连接", |s| match s.as_str() {
                    "代理" => "已观测代理连接",
                    "直连" => "已观测直连",
                    "未知" => "连接出口未知",
                    _ => "未观测到站点连接",
                })
        };
        let ready = || {
            if e.ready() {
                format!(
                    "内核于 {} 确认 · 出口{}",
                    elapsed(e.confirmed),
                    if state.is_some_and(|p| p.exit.is_some()) {
                        "见检测详情"
                    } else {
                        "未知"
                    }
                )
            } else {
                e.status.clone()
            }
        };
        match &n.page {
            Page::Daily | Page::Group(_) => {
                if let Page::Group(id) = n.page {
                    let Some((s, g)) = catalog.cluster(id) else {
                        m.status("原策略组已移除", Tone::Warn);
                        return;
                    };
                    m.section(format!("{} · {}", s.name, g.name));
                    m.button(
                        "⇄",
                        "按指定地址自动选择",
                        "每 10 分钟",
                        line(&Choice::Automatic(id), env),
                    );
                } else {
                    m.section(describe());
                    m.status(format!("配置  ·  {primary}"), Tone::Normal);
                    if let Some(s) = state {
                        if phase.pending() && !s.before.is_empty() {
                            m.label(format!("变更前  ·  {}", s.before))
                        }
                        if let Some(id) = s.health.leaf.and_then(|v| catalog.leaf(v)) {
                            m.label(format!("当前节点  ·  {}", id.1.name))
                        }
                    }
                    m.explain(ready(), confidence);
                    if !domain.is_empty() {
                        m.label(format!(
                            "预计{} · {}",
                            e.binding.estimate(&domain),
                            observed()
                        ))
                    }
                    if linked {
                        m.explain(format!("共同使用  ·  {names}"), Tone::Warn)
                    }
                    if e.binding.choice == Choice::System && e.ready() {
                        m.label(if e.proxy.is_empty() { "Windows · 未启用代理" } else { "Windows · 已启用本机代理" })
                    }
                    m.keys([
                        ("跟随系统", line(&Choice::System, env), e.binding.choice == Choice::System),
                        ("改用直连", line(&Choice::Direct, env), e.binding.choice == Choice::Direct),
                        ("暂停联网", line(&Choice::Pause, env), e.binding.choice == Choice::Pause),
                    ]);
                    if phase == Phase::Fault {
                        m.action("重试原线路", key(A::Retry(env)))
                    }
                    if e.nodes.is_empty() && catalog.available().next().is_none() {
                        if e.private {
                            m.action("添加临时本机线路", go(Page::Manual))
                        } else {
                            m.keys([
                                ("添加订阅", go(Page::Sources), true),
                                ("添加本机线路", go(Page::Manual), false),
                            ])
                        }
                    }
                    m.keys([
                        ("收藏", key(A::Filter(0)), n.tab == 0),
                        ("最近", key(A::Filter(1)), n.tab == 1),
                        ("全部", key(A::Filter(2)), n.tab == 2),
                        ("策略组", key(A::Filter(3)), n.tab == 3),
                    ]);
                }
                if n.tab == 3 && n.group.is_none() {
                    for s in catalog.available() {
                        m.section(&s.name);
                        for g in &s.current.groups {
                            m.button(
                                "◇",
                                &g.name,
                                format!("{} 条", g.members.len()),
                                go(Page::Group(g.id)),
                            )
                        }
                    }
                } else {
                    m.input(Field::Net(0));
                    let region = if n.region.is_empty() {
                        "按地区"
                    } else {
                        n.region.as_str()
                    };
                    m.keys([
                        (region, go(Page::Regions), !n.region.is_empty()),
                        ("按延迟", key(A::Sort), n.sorted),
                        ("测速", key(A::Probe(None)), false),
                    ]);
                    let rows = item_set(e, c, n, &query);
                    if rows.is_empty() {
                        m.label("没有匹配的节点，可查看全部或调整筛选")
                    } else if !query.is_empty() {
                        m.primary = Some(line(&rows[0].choice, env))
                    }
                    let start = (l.scroll / 42.) as usize;
                    let start = start.saturating_sub(38).min(rows.len());
                    let end = (start + 65 + (l.bounds.h / 42.) as usize).min(rows.len());
                    if start > 0 {
                        m.rows.push(Row::Space(start as f32 * 42.))
                    }
                    for node in &rows[start..end] {
                        let picked = e.ready() && node.choice == e.binding.choice;
                        let timing =
                            state
                                .and_then(|s| s.probes.get(&node.choice.key()))
                                .map(|(v, _)| {
                                    v.map_or_else(|| "未响应".to_string(), |n| format!("{n} ms"))
                                });
                        let note = timing.unwrap_or_else(|| {
                            if picked {
                                "当前 ›".to_string()
                            } else {
                                "详情 ›".into()
                            }
                        });
                        let title = if node.provider.is_empty() {
                            node.name.clone()
                        } else {
                            format!("{}  ·  {}", node.name, node.provider)
                        };
                        m.rows.push(Row::Node {
                            title,
                            note,
                            picked,
                            favorite: node.favorite,
                            choose: line(&node.choice, env),
                            toggle: key(A::Pin(node.choice.clone())),
                            inspect: go(Page::Node(node.choice.clone())),
                        });
                    }
                    if end < rows.len() {
                        m.rows.push(Row::Space((rows.len() - end) as f32 * 42.))
                    }
                }
                m.line();
                m.keys([
                    ("连接诊断", go(Page::Diagnostics), false),
                    ("网络管理", go(Page::Settings), false),
                    ("添加线路", go(Page::Manual), false),
                ]);
                m.toggle("仅切换 30 分钟", n.temporary, key(A::Temporary));
                if e.binding.temporary_until > now() {
                    m.status(
                        format!(
                            "{} 到期，重新核对原线路",
                            text_time(e.binding.temporary_until)
                        ),
                        Tone::Warn,
                    )
                }
            }

            Page::Manual => {
                m.input(Field::Title);
                m.input(Field::Line);
                m.input(Field::Net(9));
                m.explain("仅限 http://127.0.0.1:端口 或 socks5://127.0.0.1:端口。线路由本机服务提供，关闭后暂停联网。",Tone::Subtle);
                m.keys([
                    ("仅保存", Intent::AddRoute(env), false),
                    ("保存并使用", Intent::ApplyRoute(env), true),
                ]);
                m.primary = Some(Intent::ApplyRoute(env));
            }
            Page::Regions => {
                m.explain("按节点名称中的地区词筛选，无法证明出口位置。", Tone::Subtle);
                let mut regions = item_set(
                    e,
                    c,
                    &NetWindow {
                        tab: 2,
                        ..Default::default()
                    },
                    "",
                )
                .into_iter()
                .map(|r| r.region)
                .collect::<Vec<_>>();
                regions.sort();
                regions.dedup();
                m.action("全部地区", key(A::Region(String::new())));
                m.chips(
                    regions
                        .into_iter()
                        .map(|v| (v.clone(), key(A::Region(v.clone())), n.region == v))
                        .collect(),
                    3,
                );
            }
            Page::Node(v) => {
                m.section(catalog.label(e, v));
                if let Choice::Node(id) = v
                    && let Some((s, leaf)) = catalog.leaf(*id)
                {
                    m.label(format!("{} · {}  ·  标识 {id}", s.name, leaf.protocol));
                    m.label(format!("地区关键词  ·  {}  ·  仅代表名称", leaf.region))
                }
                if let Choice::Local(address) = v {
                    m.label(address)
                }
                if let Some((ms, at)) = state.and_then(|s| s.probes.get(&v.key())) {
                    m.label(format!(
                        "{}  ·  {}",
                        ms.map_or("不可达".to_owned(), |t| format!("{t} ms")),
                        text_time(*at)
                    ))
                } else {
                    m.label("尚未测速")
                }
                m.action("应用到此环境", line(v, env));
                m.key("检测这个节点", key(A::Probe(Some(v.clone()))));
                if matches!(v, Choice::Local(_)) {
                    danger(m, n, "移除本机线路", A::Forget(v.clone()), e.revision)
                }
            }
            Page::Settings => {
                m.section(describe());
                m.button(
                    "◎",
                    "连接诊断与日志",
                    "含端口 / 测速",
                    go(Page::Diagnostics),
                );
                if !e.private {
                    m.button(
                        "⇅",
                        "订阅与配置",
                        format!("{} 份", catalog.sources.len()),
                        go(Page::Sources),
                    )
                }
                m.button("＋", "本机线路", "HTTP / SOCKS5", go(Page::Manual));
                m.button("◇", "站点路由", "分流、冲突与例外", go(Page::Rules));
                if !e.private {
                    m.button("▤", "浏览环境", "独立 / 共享", go(Page::Environments));
                    m.button("↗", "外部链接分流", "按域名打开", go(Page::External));
                    m.button("◉", "使用 Tor Browser 打开", "先核对网址", go(Page::Tor));
                    m.toggle("启动浏览器时准备此线路", e.binding.startup, key(A::Startup));
                }
                m.button("?", "为什么在这里打开", "本地试算", go(Page::Why));
                m.line();
                m.section("环境概览");
                for v in &c.b.environments {
                    if v.private && v.id != env {
                        continue;
                    }
                    m.button(
                        "◇",
                        &v.name,
                        format!("{} · {}", c.net.phase(v.id).text(), v.label()),
                        Intent::Show(Sheet::Route(v.id)),
                    );
                }
            }
            Page::Confirm => {
                let Some((to, _, _)) = &n.candidate else {
                    m.label("请重新选择线路");
                    return;
                };
                m.section(format!("{}  →  {}", primary, catalog.label(e, to)));
                m.explain(format!("共同使用  ·  {names}"), Tone::Warn);
                let held = c.b.tabs.iter().filter(|t| t.environment == env).count();
                m.explain(format!("将关闭此环境的旧连接，影响 {held} 个标签。正在传输的任务可能需要恢复或重启，已加载的页面可手动刷新。"),Tone::Subtle);
                if *to == Choice::System {
                    m.explain("使用 Windows 代理设置。系统关闭代理时将直连。", Tone::Warn)
                }
                if *to == Choice::Direct {
                    m.explain("切换后页面按本机网络直连，不保留固定线路保护。", Tone::Warn)
                }
                m.action(
                    if linked {
                        "对上述工作区全部应用"
                    } else {
                        "确认此更改"
                    },
                    key(A::ConfirmAll),
                );
                if linked {
                    m.line();
                    m.explain("只给当前项目建立新身份，现有标签及任务继续使用原环境。新标签不保留已有登录。",Tone::Subtle);
                    m.key("新建独立环境并用于新标签", key(A::Isolate))
                }
                m.key("保留原线路", key(A::Back))
            }
            Page::Sources => {
                m.explain(format!("订阅属于本机资料。手动更新经锁定环境「{}」，定时更新经最初添加的环境。仅启用可校验的静态节点，不执行订阅的其他服务和规则。",e.name),Tone::Subtle);
                for s in &catalog.sources {
                    m.button(
                        if s.enabled { "●" } else { "○" },
                        &s.name,
                        format!(
                            "{}  ·  {}",
                            s.current.nodes.len(),
                            elapsed(s.current.created)
                        ),
                        go(Page::Source(s.id)),
                    )
                }
                m.section("添加来源");
                m.input(Field::Net(1));
                m.input(Field::Subscription);
                m.key("加密保存并拉取订阅", key(A::Import(false)));
                m.line();
                m.input(Field::Net(2));
                m.key("导入本地 YAML 或 JSON", key(A::Import(true)));
                m.explain(
                    "链接与节点配置使用当前 Windows 账号保护，其他工作区可明确选择已保存的节点。",
                    Tone::Subtle,
                )
            }
            Page::Source(id) => {
                let Some(s) = catalog.sources.iter().find(|s| s.id == *id) else {
                    m.status("此订阅已移除", Tone::Warn);
                    return;
                };
                m.section(&s.name);
                m.label(format!(
                    "{} 节点 · {} 组 · 跳过 {} 项",
                    s.current.nodes.len(),
                    s.current.groups.len(),
                    s.current.ignored
                ));
                m.label(format!("最近成功  ·  {}", text_time(s.current.created)));
                let affected = c
                    .b
                    .environments
                    .iter()
                    .filter(|v| {
                        let owns = |id: Id| {
                            std::iter::once(&s.current).chain(&s.prior).any(|v| {
                                v.nodes.iter().any(|n| n.id == id)
                                    || v.groups.iter().any(|g| g.id == id)
                            })
                        };
                        matches!(v.binding.choice,Choice::Node(k)|Choice::Automatic(k) if owns(k))
                    })
                    .map(|e| c.b.identity_label(e.id))
                    .collect::<Vec<_>>();
                if !affected.is_empty() {
                    m.explain(format!("可能影响  ·  {}。变更后重新核对线路。缺少节点的环境保持暂停，回退或启用来源可能让其恢复联网。",affected.join("、")),Tone::Warn)
                }
                let version = s.current.created;
                if s.current.remote {
                    if s.enabled {
                        m.key("立即更新并校验", key(A::Refresh(*id)))
                    }
                    m.toggle("每日更新 · 原环境就绪时", s.automatic, key(A::Daily(*id)))
                }
                m.input(Field::Net(1));
                m.key("保存别名", key(A::Rename(*id)));
                if s.prior.is_some() {
                    danger(m, n, "回退到上一个可用版本", A::Rollback(*id), version)
                }
                danger(
                    m,
                    n,
                    if s.enabled {
                        "停用来源"
                    } else {
                        "重新启用来源"
                    },
                    A::Enable(*id),
                    version,
                );
                danger(m, n, "删除来源及加密配置", A::Delete(*id), version);
            }
            Page::Diagnostics => {
                m.section(describe());
                m.status(
                    format!("策略版本 {}  ·  {}", e.revision, primary),
                    Tone::Normal,
                );
                m.explain(&e.status, confidence);
                if e.confirmed > 0 {
                    m.label(format!("上次核对  ·  {}", text_time(e.confirmed)))
                }
                if e.ready() {
                    m.label(if e.proxy.is_empty() {
                        "直连".to_string()
                    } else {
                        format!("本机入口  ·  {}", e.proxy)
                    });
                    if !domain.is_empty() {
                        m.label(format!("{domain} · {}", observed()))
                    }
                }
                if let Some(s) = state {
                    if let Some(pid) = s.health.child {
                        m.label(format!(
                            "受控服务  ·  PID {pid}  ·  {} 条连接",
                            s.health.active
                        ));
                        m.label(format!(
                            "本实例  ↓ {:.1} MiB   ↑ {:.1} MiB",
                            s.health.down as f64 / 1048576.,
                            s.health.up as f64 / 1048576.
                        ));
                    }
                    if let Some((ip, stamp)) = &s.exit {
                        m.explain(format!("{} 实测  ·  {ip}", text_time(*stamp)), Tone::Good)
                    } else {
                        m.label("尚无本线路出口实测")
                    }
                }
                m.button("↻", "重新确认线路", "重建所有连接", key(A::Retry(env)));
                m.key("复制脱敏诊断", key(A::CopyReport));
                m.section("健康检查");
                m.input(Field::Net(6));
                m.explain("用于主动测速和自动组 10 分钟巡检。由你指定 HTTPS 服务，会收到该线路的请求。更改地址后需重新应用自动组。",Tone::Subtle);
                m.key("保存检测地址", key(A::Endpoint));
                m.section("单次出口实测");
                m.input(Field::Net(5));
                m.explain(
                    "仅向上方服务请求本次出口 IP。不传递浏览记录，结果仅代表这次请求。",
                    Tone::Subtle,
                );
                m.key("通过此环境检测出口", key(A::Exit));
                m.section("仅本次运行的事件");
                if let Some(s) = state {
                    for (stamp, msg) in &s.events {
                        m.explain(format!("{}  ·  {}", text_time(*stamp), msg), Tone::Subtle)
                    }
                }
                m.explain("内置代理只监听回环地址，端口和控制凭据由实例生成。网页、下载与模型按环境核对，外部客户端的连接不在本机确认范围。",Tone::Subtle);
            }
            Page::Test => {
                m.section(format!("核对 {} 条线路", n.testing.len()));
                if e.binding.check_url.is_empty() {
                    m.status("本机线路仅测试端口。订阅节点需提供检测地址。", Tone::Warn);
                } else {
                    m.explain(
                        format!("这些线路将分别请求 {}", e.binding.check_url),
                        Tone::Subtle,
                    )
                }
                m.explain(
                    "不携带浏览信息。测速结果不代表固定出口，完成后列表顺序保持不变。",
                    Tone::Subtle,
                );
                m.keys([
                    ("设置检测地址", go(Page::Diagnostics), false),
                    ("开始测速", key(A::RunProbe), true),
                ])
            }

            Page::Environments => {
                let Some(space) = c.b.space(n.workspace) else {
                    m.label("原工作区已移除");
                    return;
                };
                m.section(format!("{}  ·  默认环境", space.name));
                m.explain("仅改变之后新建的独立标签。旧页面、站内链接、下载和任务仍走原线路。选择已有环境会共享登录、站点权限与网络。",Tone::Warn);
                for other in c.b.environments.iter().filter(|v| !v.private) {
                    m.button(
                        if other.id == space.environment {
                            "✓"
                        } else {
                            "◇"
                        },
                        &other.name,
                        other.label(),
                        key(A::Default(other.id)),
                    );
                }
                if let Some(id) = n.chosen
                    && let Some(other) = c.b.env(id)
                {
                    m.explain(
                        format!(
                            "确认把「{}」用于新标签。{} 个现存标签不受影响。",
                            other.name,
                            c.b.in_space(space.id).count()
                        ),
                        Tone::Warn,
                    );
                    m.key("确认共享并变更默认环境", key(A::Apply))
                }
                m.input(Field::Net(7));
                m.explain(
                    "新建时只复制本环境的线路与站点分流规则。不会带入登录和凭据。",
                    Tone::Subtle,
                );
                m.key("建立独立环境并设为默认", key(A::NewEnvironment));
                if target.is_some_and(|t| t.environment != space.environment) {
                    m.line();
                    m.explain(
                        "当前页仍显示原身份。可在新身份另开安全的公开链接。",
                        Tone::Subtle,
                    );
                    m.key("在新环境打开此链接的副本", key(A::Relocate))
                }
            }
            Page::Rules => {
                m.explain(format!("原环境  ·  {names}。按从上向下的第一条命中决定。*.example.com 包含根域与子域。例外会让所选站点直接连接。"),Tone::Warn);
                if matches!(e.binding.choice, Choice::Direct | Choice::Pause | Choice::System) {
                    m.status("只有固定线路使用节点分流规则", Tone::Warn)
                }
                danger(
                    m,
                    n,
                    if e.binding.use_rules {
                        "关闭规则并重建连接"
                    } else {
                        "开启规则并重建连接"
                    },
                    A::ToggleRules,
                    e.revision,
                );
                for (i, r) in e.binding.rules.iter().enumerate() {
                    let earlier = e.binding.rules[..i]
                        .iter()
                        .position(|x| x.pattern.applies(&r.pattern.host));
                    m.label(format!(
                        "{}  ·  {} → {}",
                        i + 1,
                        r.pattern.title(),
                        r.output.label()
                    ));
                    if let Some(j) = earlier {
                        m.status(format!("根域可能被第 {} 条优先匹配", j + 1), Tone::Warn)
                    }
                    m.keys([
                        ("上移", key(A::Up(i)), false),
                        ("移除", key(A::DropRule(i)), false),
                    ])
                }
                if e.binding.use_rules {
                    m.explain("编辑已启用的规则会立即重建此环境的连接。", Tone::Warn)
                }
                m.input(Field::Net(3));
                m.keys([
                    ("指定线路", key(A::NewRule(RouteRule::Proxy)), true),
                    ("直连例外", key(A::NewRule(RouteRule::Direct)), false),
                    ("阻止", key(A::NewRule(RouteRule::Block)), false),
                ]);
                if let Some((a, _)) = &n.armed
                    && matches!(a, A::NewRule(_) | A::Up(_) | A::DropRule(_))
                {
                    m.key("确认规则与影响范围", key(a.clone()))
                }
                m.button("?", "只读试算", "不会请求站点", go(Page::Why))
            }
            Page::External => {
                m.explain("只选择来自浏览器外部的新链接。不影响站内跳转、弹出页、登录回调和现有页面。第一条有效匹配优先。",Tone::Subtle);
                for (i, r) in catalog.external.iter().enumerate() {
                    let destination =
                        c.b.space(r.workspace)
                            .filter(|w| w.environment == r.environment)
                            .map_or("目标已变化", |v| v.name.as_str());
                    m.button(
                        "×",
                        format!("{}  ·  {}", i + 1, r.pattern.title()),
                        destination,
                        key(A::DropExternal(i)),
                    )
                }
                m.input(Field::Net(3));
                m.label("将新外部链接交给哪个工作区");
                for w in &c.b.workspaces {
                    if let Some(e) = c.b.env(w.environment).filter(|e| !e.private) {
                        m.button(&w.icon, &w.name, &e.name, key(A::BindExternal(w.id)))
                    }
                }
                m.button("?", "只读试算", "不会请求站点", go(Page::Why))
            }
            Page::Why => {
                m.section(describe());
                m.explain(ready(), confidence);
                if let Some(t) = target {
                    let origin = if t.source.is_some() {
                        "继承来源标签身份"
                    } else if let Some(why) = &t.act.origin_note {
                        why.as_str()
                    } else {
                        "打开时所选环境"
                    };
                    m.label(format!("当前页  ·  {origin}"));
                }
                m.input(Field::Net(4));
                m.action("本地试算", key(A::Try));
                let input = if n.trial.is_empty() {
                    &domain
                } else {
                    &n.trial
                };
                if !input.is_empty() {
                    m.section(input);
                    m.label(format!("当前环境预计  ·  {}", e.binding.estimate(input)));
                    if catalog.external(&c.b, input).is_none() {
                        m.label("无有效外链规则，多身份时将先询问")
                    }
                    let first = catalog.external(&c.b, input).map(|(i, _)| i);
                    for (i, r) in catalog
                        .external
                        .iter()
                        .enumerate()
                        .filter(|(_, r)| r.pattern.applies(input))
                    {
                        let ws =
                            c.b.space(r.workspace)
                                .filter(|w| w.environment == r.environment);
                        let label = if Some(i) == first {
                            "外部打开首选"
                        } else if ws.is_none() {
                            "已忽略 · 目标变化"
                        } else {
                            "已忽略 · 有更早匹配"
                        };
                        m.explain(
                            format!(
                                "{label} · {} → {}",
                                r.pattern.title(),
                                ws.map_or("失效", |w| w.name.as_str())
                            ),
                            Tone::Subtle,
                        );
                    }
                    let mut used = false;
                    for (i, r) in e
                        .binding
                        .rules
                        .iter()
                        .enumerate()
                        .filter(|(_, r)| r.pattern.applies(input))
                    {
                        let reason = if !e.binding.use_rules || !e.binding.managed() {
                            "未启用"
                        } else if used {
                            "忽略 · 有更早匹配"
                        } else {
                            "命中"
                        };
                        used = true;
                        m.label(format!(
                            "第 {} 条线路规则 · {} · {reason}",
                            i + 1,
                            r.output.label()
                        ));
                    }
                }
                m.key("管理站点路由", go(Page::Rules));
                if !e.private {
                    m.key("管理外部链接分流", go(Page::External))
                }
            }
            Page::Tor => {
                let Some(link) = target.and_then(tor_link) else {
                    m.explain(
                        "仅可交接普通、安全重放的公开网址。不能包含登录、查询、片段或临时参数。",
                        Tone::Warn,
                    );
                    return;
                };
                m.section("仅交接以下网址");
                m.paragraph(link);
                m.explain("请指定自己已安装的独立 Tor Browser。外部浏览器的网络、隐私及本地历史由其自身控制。未检测到程序就保留原页。",Tone::Warn);
                m.input(Field::Net(8));
                danger(m, n, "仅交接上述网址", A::SendTor, e.revision)
            }
        }
    }
}
fn tor_link(t: &Tab) -> Option<String> {
    if !t.act.get_document || !t.durable() || t.act.non_replayable || t.act.dirty {
        return None;
    }
    let link = navigation::public_link(&t.url)?;
    let url = url::Url::parse(&link).ok()?;
    if !matches!(url.host()?,url::Host::Domain(d) if d.contains('.')&&!d.ends_with(".local"))
        || url.path().contains(['%', ';', '='])
        || url.path_segments()?.any(|v| {
            v.len() > 32
                || matches!(
                    v.to_ascii_lowercase().as_str(),
                    "login"
                        | "callback"
                        | "oauth"
                        | "sso"
                        | "auth"
                        | "reset"
                        | "verify"
                        | "recover"
                )
        })
    {
        return None;
    }
    Some(link)
}
fn tor_handoff(input: &str, url: &str) -> Fallible {
    let path = PathBuf::from(input.trim_matches(['"', ' ']));
    if !path.is_absolute()
        || path.to_string_lossy().starts_with(r"\\")
        || path
            .components()
            .any(|v| v == std::path::Component::ParentDir)
        || path
            .file_name()
            .is_none_or(|v| !v.eq_ignore_ascii_case("firefox.exe"))
    {
        return Err("请选择已安装的 Tor Browser 目录中的 Browser\\firefox.exe".into());
    }
    let dir = path.parent().ok_or("无效程序位置")?;
    if dir
        .file_name()
        .is_none_or(|v| !v.eq_ignore_ascii_case("Browser"))
        || !dir.join("TorBrowser/Tor/tor.exe").is_file()
        || !dir.join("TorBrowser/Data/Browser/profile.default").is_dir()
        || !path.is_file()
    {
        return Err("未找到完整 Tor Browser，未改用其他浏览器".into());
    }
    std::process::Command::new(&path)
        .current_dir(dir)
        .arg("-new-tab")
        .arg(url)
        .spawn()
        .map_err(|_| "无法启动指定的外部浏览器")?;
    Ok(())
}

impl NetWindow {
    fn push(&mut self, page: Page, y: f32) -> f32 {
        if self.page == page {
            return y;
        }
        if self.previous.len() >= 10 {
            self.previous.remove(0);
        }
        self.previous
            .push((std::mem::replace(&mut self.page, page), y));
        self.armed = None;
        0.
    }
    fn back(&mut self) -> f32 {
        let (page, y) = self.previous.pop().unwrap_or_default();
        self.page = page;
        if self.page == Page::Daily {
            self.group = None
        }
        self.armed = None;
        self.candidate = None;
        self.chosen = None;
        y
    }
    fn arm(&mut self, a: &A, revision: u64) -> bool {
        if self.armed.take() == Some((a.clone(), revision)) {
            true
        } else {
            self.armed = Some((a.clone(), revision));
            false
        }
    }
    fn pick(&mut self, c: &mut Core, choice: Choice, y: &mut f32) -> Fallible {
        let e = c.b.env(self.env).ok_or("目标环境已关闭")?;
        if !choice.validate() {
            return Err("请重新选择线路".into());
        }
        if matches!(choice, Choice::Node(_) | Choice::Automatic(_))
            && c.b.network.source(&choice).is_none()
        {
            return Err("已停用或失效，请刷新订阅".into());
        }
        if matches!(choice, Choice::Automatic(_)) && !probe_url(&e.binding.check_url) {
            return Err("请在连接诊断里设置健康检查地址".into());
        }
        let users = affected(&c.b, self.env);
        if users.len() > 1 || matches!(choice, Choice::Direct | Choice::System) && choice != e.binding.choice {
            self.candidate = Some((choice, e.revision, users));
            *y = self.push(Page::Confirm, *y);
            return Ok(());
        }
        self.change(c, choice)
    }
    fn change(&mut self, c: &mut Core, choice: Choice) -> Fallible {
        let e = c.b.env_mut(self.env).ok_or("目标环境已关闭")?;
        if self.temporary {
            if e.binding.previous.is_none() {
                e.binding.previous = Some(e.binding.choice.clone())
            }
            e.binding.temporary_until = now() + 30 * 60 * 1000;
        } else {
            e.binding.previous = None;
            e.binding.temporary_until = 0
        }
        e.binding.direct_selected |= choice == Choice::Direct;
        e.binding.choice = choice;
        self.temporary = false;
        c.net.status.remove(&self.env);
        if let Err(err) = c.rebind(self.env) {
            c.route_failed(self.env, err.clone());
            return Err(err);
        }
        Ok(())
    }
    fn isolate(&mut self, c: &mut Core, name: &str, choice: Choice) -> Fallible<Id> {
        let space = c.b.space(self.workspace).ok_or("原工作区不可用")?;
        let e =
            c.b.env(self.env)
                .filter(|e| !e.private)
                .ok_or("临时环境不可复制")?;
        if c.b.env(space.environment).is_none_or(|v| v.private) {
            return Err("不能变更临时工作区的默认身份".into());
        }
        let title = name.trim();
        if !source::displayable(title) || c.b.environments.iter().any(|v| v.name == title) {
            return Err("请使用未被占用的环境名称".into());
        }
        let mut binding = e.binding.clone();
        binding.direct_selected |= choice == Choice::Direct;
        binding.choice = choice;
        binding.previous = None;
        binding.temporary_until = 0;
        binding.startup = false;
        binding.recent.clear();
        let mut fresh = Environment::new(0, title.into(), false, binding.offline_address());
        fresh.nodes = e.nodes.clone();
        fresh.binding = binding;
        let id = c.b.allocate();
        fresh.id = id;
        c.b.environments.push(fresh);
        c.b.space_mut(self.workspace).unwrap().environment = id;
        c.changed();
        c.ensure_network(id);
        Ok(id)
    }
}
impl Shell {
    fn route_layer(&mut self) -> Option<&mut Layer> {
        self.stack
            .last_mut()
            .or_else(|| self.dock.as_mut().map(|v| &mut v.1))
    }
    pub fn network_command(
        &mut self,
        c: &mut Core,
        a: Intent,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        if let Intent::Net(A::Retry(env)) = a
            && self.stack.is_empty()
            && c.b.space(self.ws).is_some_and(|s| {
                std::iter::once(s.active)
                    .chain(s.split.iter().copied())
                    .chain(self.surfaces.target())
                    .any(|id| {
                        c.b.tab(id).is_some_and(|t| {
                            t.environment == env
                                && (t.transient.is_none() || t.transient == Some(self.id))
                        })
                    })
            })
        {
            c.ensure_network(env);
            if c.b
                .env(env)
                .is_some_and(|e| e.binding.choice == Choice::Pause)
            {
                return Err("此环境由你暂停，需先选择一条线路".into());
            }
            return c.rebind(env);
        }
        let l = self.route_layer().ok_or("原面板已关闭")?;
        let mut n = l.network.take().ok_or("请从原线路面板操作")?;
        let mut scroll = l.scroll;
        let result = self.net_execute(c, &mut n, &mut scroll, a, w, cx);
        if let Some(layer) = self.route_layer() {
            layer.network = Some(n);
            layer.scroll = scroll;
        }
        self.ui_dirty = true;
        result
    }
    fn net_execute(
        &mut self,
        c: &mut Core,
        n: &mut NetWindow,
        y: &mut f32,
        id: Intent,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let env = n.env;
        let b = &c.b;
        let e = b.env(env).ok_or("原环境已关闭")?;
        let revision = e.revision;
        let a = match id {
            Intent::Net(v) => v,
            Intent::ChangeRoute(e, s) if e == env => A::Pick(Choice::address(&s)),
            Intent::ApplyRoute(k) | Intent::AddRoute(k) if k == env => {
                let address = self
                    .text(Field::Line, cx)
                    .trim()
                    .trim_end_matches('/')
                    .to_owned();
                let title = self.text(Field::Title, cx).trim().to_string();
                let group = self.text(Field::Net(9), cx).trim().to_string();
                if !valid_route(&address) || matches!(address.as_str(), "" | "pause") {
                    return Err("请使用 http://127.0.0.1:端口 或 socks5://127.0.0.1:端口".into());
                }
                if !title.is_empty() && !source::displayable(&title)
                    || !group.is_empty() && !source::displayable(&group)
                {
                    return Err("请检查名称和分组".into());
                }
                let e = c.b.env_mut(env).unwrap();
                let name = if title.is_empty() {
                    address.clone()
                } else {
                    title
                };
                if let Some(node) = e.nodes.iter_mut().find(|v| v.address == address) {
                    node.name = name;
                    node.group = group;
                    node.favorite = true;
                } else {
                    e.nodes.push(Node {
                        name,
                        address: address.clone(),
                        favorite: true,
                        group,
                    });
                }
                c.changed();
                *y = n.back();
                n.tab = 0;
                self.set(Field::Line, "", w, cx);
                self.set(Field::Title, "", w, cx);
                self.set(Field::Net(9), "", w, cx);
                self.for_shell(w, cx);
                if matches!(id, Intent::ApplyRoute(_)) {
                    return n.pick(c, Choice::Local(address), y);
                }
                return Ok(());
            }
            _ => return Err("线路面板的目标已经改变".into()),
        };
        if !matches!(
            a,
            A::NewRule(_)
                | A::ToggleRules
                | A::Up(_)
                | A::DropRule(_)
                | A::Enable(_)
                | A::Rollback(_)
                | A::Delete(_)
                | A::Forget(_)
                | A::SendTor
        ) {
            n.armed = None
        }
        match &a {
            A::To(page) => {
                self.for_shell(w, cx);
                self.clear_secrets(w, cx);
                if let Page::Group(g) = page {
                    n.group = Some(*g);
                    n.tab = 2;
                }
                if page == &Page::Sources {
                    self.set(Field::Net(1), "", w, cx)
                }
                if let Page::Source(id) = page
                    && let Some(s) = b.network.sources.iter().find(|s| s.id == *id)
                {
                    self.set(Field::Net(1), &s.name, w, cx)
                }
                if matches!(page, Page::Why) {
                    self.set(Field::Net(4), "", w, cx);
                    n.trial.clear()
                }
                *y = n.push(page.clone(), *y)
            }
            A::Back => {
                *y = n.back();
                self.clear_secrets(w, cx);
                self.for_shell(w, cx)
            }
            A::Filter(tab) => {
                n.tab = *tab;
                n.group = None;
                n.sorted = false;
                *y = 0.
            }
            A::Region(region) => {
                n.region = region.clone();
                *y = n.back();
            }
            A::Sort => {
                n.sorted = !n.sorted;
                n.order.clear();
                if let Some(s) = c.net.live.get(&env) {
                    n.order.extend(
                        s.probes
                            .iter()
                            .filter_map(|(v, (ms, _))| ms.map(|k| (v.clone(), k))),
                    )
                }
            }
            A::Pick(v) => n.pick(c, v.clone(), y)?,
            A::Pin(Choice::Local(address)) => {
                let node =
                    c.b.env_mut(env)
                        .unwrap()
                        .nodes
                        .iter_mut()
                        .find(|v| &v.address == address)
                        .ok_or("节点已移除")?;
                node.favorite = !node.favorite;
                c.changed()
            }
            A::Pin(Choice::Node(node)) => {
                let selected = &mut c.b.env_mut(env).unwrap().binding.favorites;
                if !selected.insert(*node) {
                    selected.remove(node);
                }
                c.changed()
            }
            A::Retry(id) if *id == env => {
                if e.binding.choice == Choice::Pause {
                    return Err("已主动暂停，请从列表明确选择线路".into());
                }
                if let Err(err) = c.rebind(env) {
                    c.route_failed(env, err.clone());
                    return Err(err);
                }
            }
            A::Forget(Choice::Local(v)) => {
                if e.binding.choice == Choice::Local(v.clone())
                    || e.binding.previous.as_ref() == Some(&Choice::Local(v.clone()))
                {
                    return Err("此线路仍由当前策略或到期回退使用，请先切换".into());
                }
                if !n.arm(&a, revision) {
                    return Ok(());
                }
                let e = c.b.env_mut(env).unwrap();
                e.nodes.retain(|r| &r.address != v);
                e.binding.recent.retain(|a| a != v);
                *y = n.back();
                c.changed()
            }
            A::Cancel => {
                for op in c.net.pending.values().filter(|op| op.env == env) {
                    op.stop.stop()
                }
                c.repaint()
            }
            A::Temporary => n.temporary = !n.temporary,
            A::ConfirmAll | A::Isolate => {
                let (choice, rev, users) = n.candidate.clone().ok_or("请重新选择线路")?;
                if rev != revision || users != affected(b, env) {
                    return Err("使用范围已变化，已保留原策略，请重新选择".into());
                }
                if a == A::Isolate {
                    let title = format!(
                        "{} · 独立 {}",
                        b.space(n.workspace).ok_or("原工作区已关闭")?.name,
                        b.environments.len() + 1
                    );
                    n.isolate(c, &title, choice)?;
                    self.say("新标签将使用独立环境，已打开标签仍在原环境")
                } else {
                    n.change(c, choice)?
                }
                *y = n.back()
            }
            A::NewEnvironment => {
                let choice = e.binding.choice.clone();
                n.isolate(c, &self.text(Field::Net(7), cx), choice)?;
                self.say("已建立独立环境，新标签使用新身份")
            }
            A::Default(id) => {
                if e.private || b.env(*id).is_none_or(|v| v.private) {
                    return Err("临时身份不能用于共享".into());
                }
                n.chosen = Some(*id)
            }
            A::Apply => {
                let chosen = n.chosen.take().ok_or("请先选择目标环境")?;
                if e.private || b.env(chosen).is_none_or(|v| v.private) {
                    return Err("所选环境已变化".into());
                }
                let space = c.b.space_mut(n.workspace).ok_or("工作区已关闭")?;
                space.environment = chosen;
                c.changed();
                c.ensure_network(chosen);
                self.say("已更改默认环境，仅新标签生效")
            }
            A::Relocate => {
                let origin = b.resolve(n.origin.ok_or("原页面已变化")?)?;
                if !origin.act.get_document
                    || !origin.durable()
                    || origin.act.dirty
                    || origin.act.non_replayable
                    || b.private(origin.id)
                {
                    return Err("当前页面不能安全重放".into());
                }
                let url = navigation::public_link(&origin.url)
                    .ok_or("仅可在新身份打开无查询、无片段的公开网址")?;
                let space = b.space(n.workspace).ok_or("目标工作区已关闭")?;
                if space.environment == origin.environment {
                    return Err("此页已属于默认环境".into());
                }
                c.b.open(n.workspace, &url, None, false, true)?;
                c.changed();
                self.say("已另开公开网址，原页和表单保留")
            }
            A::Probe(only) => {
                n.testing = if let Some(v) = only {
                    vec![v.clone()]
                } else {
                    item_set(e, c, n, &self.text(Field::Net(0), cx).trim().to_lowercase())
                        .into_iter()
                        .map(|r| r.choice)
                        .collect()
                };
                if n.testing.is_empty() {
                    return Err("当前没有可测速的节点".into());
                }
                *y = n.push(Page::Test, *y)
            }
            A::RunProbe => {
                c.net_measure(self.id, env, n.testing.clone())?;
                *y = n.back()
            }
            A::Endpoint => {
                let url = self.text(Field::Net(6), cx).trim().to_owned();
                if !url.is_empty() && !probe_url(&url) {
                    return Err("请输入无查询、无身份的 HTTPS 地址".into());
                }
                if url.is_empty() && matches!(e.binding.choice, Choice::Automatic(_)) {
                    return Err("请先切换到手动固定线路".into());
                }
                c.b.env_mut(env).unwrap().binding.check_url = url;
                c.changed();
                self.say("检测地址已保存")
            }
            A::Exit => c.net_exit(self.id, env, self.text(Field::Net(5), cx).trim().into())?,
            A::CopyReport => {
                cx.write_to_clipboard(ClipboardItem::new_string(summary(c, e)));
                self.say("脱敏摘要已复制")
            }

            A::Import(file) => {
                let name = self.text(Field::Net(1), cx).trim().to_string();
                let input = if *file {
                    source::Input::FromFile(PathBuf::from(
                        self.text(Field::Net(2), cx).trim_matches([' ', '"']),
                    ))
                } else {
                    source::Input::FromAddress(Zeroizing::new(self.text(Field::Subscription, cx)))
                };
                self.clear_secrets(w, cx);
                c.net_import(self.id, env, input, name, None)?;
                self.set(Field::Net(1), "", w, cx);
                self.set(Field::Net(2), "", w, cx);
                *y = 0.
            }
            A::Refresh(id) => {
                let original = b
                    .network
                    .available()
                    .find(|v| v.id == *id && v.current.remote)
                    .ok_or("订阅已停用或没有更新地址")?
                    .clone();
                c.net_import(
                    self.id,
                    env,
                    source::Input::Refresh(original.current),
                    original.name,
                    Some(*id),
                )?
            }
            A::Enable(id) | A::Rollback(id) | A::Delete(id) | A::Daily(id) | A::Rename(id) => {
                let id = *id;
                if e.private {
                    return Err("临时身份不管理常规订阅".into());
                }
                let stamp = b
                    .network
                    .sources
                    .iter()
                    .find(|s| s.id == id)
                    .ok_or("来源已移除")?
                    .current
                    .created;
                if !matches!(a, A::Daily(_) | A::Rename(_)) && !n.arm(&a, stamp) {
                    return Ok(());
                }
                match a {
                    A::Delete(_) => {
                        let mut next = b.network.clone();
                        next.sources.retain(|v| v.id != id);
                        c.commit_sources(next, id)?;
                        *y = n.back()
                    }
                    A::Enable(_) => c.net_modify(id, |v| {
                        v.enabled = !v.enabled;
                        Ok(())
                    })?,
                    A::Daily(_) => c.net_modify(id, |v| {
                        v.automatic = !v.automatic;
                        Ok(())
                    })?,
                    A::Rollback(_) => c.net_modify(id, |v| {
                        let prev = v.prior.as_mut().ok_or("尚无可回退版本")?;
                        std::mem::swap(&mut v.current, prev);
                        v.automatic = false;
                        Ok(())
                    })?,
                    A::Rename(_) => {
                        let name = self.text(Field::Net(1), cx).trim().to_owned();
                        if !source::displayable(&name)
                            || b.network
                                .sources
                                .iter()
                                .any(|s| s.id != id && s.name == name)
                        {
                            return Err("请使用新的简明别名".into());
                        }
                        c.net_modify(id, |s| {
                            s.name = name;
                            Ok(())
                        })?;
                        self.say("已更新别名")
                    }
                    _ => {}
                }
            }
            A::Try => {
                let raw = self.text(Field::Net(4), cx);
                let raw = raw.trim();
                let domain = if raw.contains("://") {
                    navigation::host(&navigation::checked_web(raw)?)
                } else {
                    raw.into()
                };
                n.trial = Pattern::new(&domain)?.host
            }
            A::NewRule(_) | A::Up(_) | A::DropRule(_) | A::ToggleRules => {
                let mut plan = e.binding.clone();
                match &a {
                    A::NewRule(output) => {
                        let pattern = Pattern::new(&self.text(Field::Net(3), cx))?;
                        if plan.rules.len() >= 1024
                            || plan.rules.iter().any(|r| r.pattern == pattern)
                        {
                            return Err("规则已存在或达到上限，请先调整现有条目".into());
                        }
                        plan.rules.push(NetworkRule {
                            pattern,
                            output: *output,
                        })
                    }
                    A::DropRule(i) if *i < plan.rules.len() => {
                        plan.rules.remove(*i);
                    }
                    A::Up(i) if *i > 0 && *i < plan.rules.len() => plan.rules.swap(*i, *i - 1),
                    A::ToggleRules => plan.use_rules = !plan.use_rules,
                    _ => return Err("规则位置已变化或已在最前".into()),
                }
                let active = plan.use_rules || e.binding.use_rules;
                if (active || affected(b, env).len() > 1) && !n.arm(&a, revision) {
                    return Ok(());
                }
                c.b.env_mut(env).unwrap().binding = plan;
                c.changed();
                self.set(Field::Net(3), "", w, cx);
                if active && let Err(err) = c.rebind(env) {
                    c.route_failed(env, err.clone());
                    return Err(err);
                }
            }
            A::Startup => {
                let e = c.b.env_mut(env).unwrap();
                e.binding.startup = !e.binding.startup;
                c.changed()
            }
            A::BindExternal(space) => {
                let space = b.space(*space).ok_or("目标工作区不存在")?;
                let pattern = Pattern::new(&self.text(Field::Net(3), cx))?;
                if b.env(space.environment).is_none_or(|e| e.private) || e.private {
                    return Err("外部链接不能自动分流至临时身份".into());
                }
                if b.network.external.len() >= 1024
                    || b.network.external.iter().any(|v| v.pattern == pattern)
                {
                    return Err("规则已存在或达到上限".into());
                }
                let row = ExternalRule {
                    pattern,
                    workspace: space.id,
                    environment: space.environment,
                };
                c.b.network.external.push(row);
                self.set(Field::Net(3), "", w, cx);
                c.changed()
            }
            A::DropExternal(i) if *i < b.network.external.len() => {
                c.b.network.external.remove(*i);
                c.changed()
            }
            A::SendTor => {
                let t = b.resolve(n.origin.ok_or("原页面已关闭")?)?;
                if e.private || b.private(t.id) {
                    return Err("临时页面不交接".into());
                }
                let link = tor_link(t).ok_or("网址已变化，不交接到外部浏览器")?;
                let exe = self.text(Field::Net(8), cx);
                let mut stamp = std::collections::hash_map::DefaultHasher::new();
                use std::hash::{Hash, Hasher};
                (&link, &exe, revision).hash(&mut stamp);
                let fingerprint = stamp.finish();
                if !n.arm(&a, fingerprint) {
                    self.say("请核对程序位置和上方完整网址，再点一次交接");
                    return Ok(());
                }
                tor_handoff(&exe, &link)?;
                self.say("网址已交给外部程序，打开结果未知")
            }
            _ => return Err("原网络操作已失效".into()),
        }
        Ok(())
    }

    pub fn open_external(
        &mut self,
        c: &mut Core,
        workspace: Id,
        url: &str,
        why: String,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let url = navigation::checked_web(url)?;
        let space = c.b.space(workspace).ok_or("目标工作区已移除")?;
        let owner = space.window;
        if c.b.env(space.environment).is_none_or(|e| e.private) {
            return Err("请先选择可用的普通环境".into());
        }
        let id = c.b.open(workspace, &url, None, false, true)?;
        c.b.tab_mut(id).unwrap().act.origin_note = Some(why);
        self.stack.clear();
        self.for_shell(w, cx);
        if owner == self.id {
            self.ws = workspace;
            c.b.switch(workspace)?;
            self.to_page = Some(id)
        } else {
            c.notify(owner, crate::runtime::Notice::Switch(workspace))
        }
        c.changed();
        Ok(())
    }
}
