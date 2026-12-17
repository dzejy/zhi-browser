use super::*;

impl Shell {
    pub fn site_panel(&self, c: &Core, l: &Layer, m: &mut Panel, _cx: &Cx, tool: Tool) {
        let t = l.target;
        let Some(env) = c.b.env(t.environment) else {
            m.status("来源环境已移除", Tone::Warn);
            return;
        };
        let Ok(tab) = c.b.resolve(t) else {
            m.status("原网页已改变，请从目标页重新打开", Tone::Warn);
            return;
        };
        let Some(frame) = self.site_ui.frames.get(&(t, tool)) else {
            m.label("请重新打开此工具");
            return;
        };
        let origin = rules::origin(&tab.url);
        if frame.origin != origin {
            m.status("来源已改变，请重新选择", Tone::Warn);
            return;
        }
        let current = origin.as_deref().unwrap_or("新标签页");
        let lumen = c.b.look(t.workspace).style == Style::Lumen;
        let cfg = c.sites.book.site(t.environment, current);
        let state = c.sites.live.get(&t);
        let go = |task| intent(t, tool, task);
        m.badge = rules::clean(&env.name, 14);
        let space =
            c.b.space(t.workspace)
                .map_or("原工作区", |s| s.name.as_str());
        if lumen && space == env.name {
            m.status(rules::clean(current, 54), Tone::Accent);
        } else if lumen {
            m.status(
                format!(
                    "{}  ·  {}",
                    rules::clean(space, 9),
                    rules::clean(current, 40)
                ),
                Tone::Accent,
            );
        } else {
            m.section(format!("{}  /  标签 {}", rules::clean(space, 16), t.tab));
            m.label(current);
        }
        if let Some(e) = &c.sites.locked {
            m.explain(e, Tone::Bad)
        }
        if tab.act.restricted && matches!(tool, Tool::Scripts | Tool::Extensions | Tool::Media) {
            m.explain(
                "此页有通话、受保护媒体或敏感输入。已暂停内置脚本、画面采集和自动设置。已授权的普通标签扩展仍可能访问此页。",
                Tone::Warn,
            );
        }
        if tab.transient.is_some() {
            m.section("临时查阅");
            m.explain(if env.private {
                "使用临时环境。查阅期间不新增网站授权，不运行扩展脚本，不保存站点设置。"
            } else {
                "沿用原环境的登录和已有权限。查阅期间不新增授权，不运行内置脚本。已授权的普通标签扩展仍可能读取或修改页面。需要隔离时请使用无痕环境。"
            },Tone::Subtle);
            if tab.transient == Some(self.id) && self.surfaces.lens.is_some_and(|p| p.tab == t.tab)
            {
                m.key(
                    "转为标签并保留",
                    Intent::SpaceOp(crate::spaces::Op::Promote),
                );
            }
            if tool == Tool::Privacy {
                if let Some(s) = state.filter(|s| !s.permission.is_empty()) {
                    m.label(&s.permission)
                }
                if frame.view == View::Permissions {
                    self.site_permission_panel(c, t, m, lumen);
                } else if origin.is_some() {
                    m.key("查看当前网站权限", go(Task::CheckPermissions));
                }
            } else if tool == Tool::Filter {
                let n = state.map_or(0, |s| s.blocked);
                m.label(format!("此页已拦截 {n} 次"));
                if let Some(s) = state {
                    for domain in &s.hosts {
                        m.label(domain)
                    }
                }
            }
            if tool != Tool::Media {
                return;
            }
        }
        if self
            .site_ui
            .io
            .is_some_and(|(_, target, source)| target == t && source == tool)
        {
            m.status("正在选择或读取本机文件…", Tone::Subtle);
        }
        if c.sites
            .saving
            .as_ref()
            .is_some_and(|s| s.env == t.environment)
        {
            m.status("正在写入本机配置…", Tone::Subtle)
        }
        if let Some((ticket, _, critical)) = frame.proposal {
            confirmation(c, m, t, tool, (ticket, critical), current, frame);
            return;
        }
        if frame.view != View::Main {
            let back = match frame.view {
                View::Acquire(i) | View::EnableSaved(i) => View::Service(i),
                View::Review => View::Add,
                View::Code(None, _, _) => View::Review,
                View::Code(Some(id), _, _) => View::Source(id),
                View::Source(id) => View::Item(id),
                View::Access(_) | View::Accounts(_) if tool == Tool::Privacy => View::Manage,
                _ => View::Main,
            };
            m.button("‹", "返回", tool.label(), go(Task::Go(back)));
        }
        if env.private && !matches!(tool, Tool::Privacy | Tool::Filter | Tool::Media) {
            m.explain(
                "临时环境不安装脚本、不运行扩展，不访问密码库，也不记录网站授权。",
                Tone::Subtle,
            );
            m.tool(Tool::Privacy);
            return;
        }
        if !env.private
            && let Some((message, ok)) = state.and_then(|s| s.results.get(&tool))
        {
            m.explain(
                message.to_string(),
                if *ok { Tone::Good } else { Tone::Warn },
            );
        }
        if !env.private {
            match frame.view {
                View::Service(i) => return companion::panel(m, c, t, i, lumen, tool),
                View::Acquire(i) => return companion::review(m, i, t, tool, false),
                View::EnableSaved(i) => return companion::review(m, i, t, tool, true),
                View::Main => companion::menu(m, tool, t),
                _ => {}
            }
        }
        match tool {
            Tool::Passwords => self.vault_panel(c, t, frame, m, lumen),
            Tool::Privacy => {
                let scope =
                    c.b.workspaces
                        .iter()
                        .filter(|s| s.environment == t.environment)
                        .map(|w| rules::clean(&w.name, 20))
                        .collect::<Vec<_>>();
                let policy = c.sites.book.policy(t.environment);
                if frame.view == View::Permissions {
                    self.site_permission_panel(c, t, m, lumen);
                    return;
                }
                if env.private {
                    m.section("仅本次临时查阅");
                    m.paragraph("最后一个临时页面关闭后释放独立会话。不记录脚本、站点偏好或普通历史。主动保存的文件仍保留。");
                    if origin.is_some() {
                        m.key("查看当前网站权限", go(Task::CheckPermissions));
                    }
                    m.tool(Tool::Filter);
                    return;
                }
                if frame.view == View::Inventory {
                    self.privacy_inventory(c, t, m, lumen);
                } else if let View::Accounts(page) = frame.view {
                    self.privacy_accounts(c, t, m, page, lumen, tool);
                } else if let View::Access(page) = frame.view {
                    self.privacy_access(c, t, m, page, lumen);
                } else if frame.view == View::Manage {
                    m.section("此环境内的站点数据");
                    m.explain(
                        format!("涉及 {} 个工作区。{}", scope.len(), scope.join("、")),
                        Tone::Subtle,
                    );
                    let clearing = c.sites.clearing.contains_key(&t.environment);
                    if clearing {
                        m.status("正在等待内核确认…", Tone::Warn)
                    } else if c.routes.contains(&t.environment) && !c.network_waiting(t.environment)
                    {
                        m.button(
                            "−",
                            "清理 HTTP 缓存",
                            "下次重新获取",
                            go(Task::Ask(Critical::Clear {
                                cookies: false,
                                cache: true,
                            })),
                        );
                        m.button(
                            "−",
                            "清理 Cookie",
                            "会影响登录",
                            go(Task::Ask(Critical::Clear {
                                cookies: true,
                                cache: false,
                            })),
                        );
                        m.danger(
                            "清理上述两项…",
                            go(Task::Ask(Critical::Clear {
                                cookies: true,
                                cache: true,
                            })),
                        );
                    } else {
                        m.label("浏览环境尚未就绪，待线路状态确认后再试")
                    }
                    if let Some(note) = c.sites.feedback.get(&t.environment) {
                        m.explain(note.to_owned(), Tone::Good)
                    }
                    m.line();
                    m.section("授权与排除");
                    m.button(
                        "✓",
                        "脚本、扩展与自动拒绝",
                        "逐项撤销",
                        go(Task::Go(View::Access(0))),
                    );
                    m.button(
                        "◈",
                        "管理已登记的账号",
                        "仅查看名称或移除",
                        go(Task::Go(View::Accounts(0))),
                    );
                    if origin.is_some() {
                        m.section("当前网站");
                        m.button(
                            "✓",
                            "查看内核记录的权限",
                            "管理",
                            go(Task::CheckPermissions),
                        );
                        m.danger(
                            "清理当前主机 Cookie…",
                            go(Task::Ask(Critical::ClearCurrent { cookies: true })),
                        );
                        m.danger(
                            "清理本站网页存储…",
                            go(Task::Ask(Critical::ClearCurrent { cookies: false })),
                        );
                        m.danger(
                            "撤销本站的脚本、样式和扩展拦截授权…",
                            go(Task::Ask(Critical::RevokeSite)),
                        );
                        m.danger("还原本站偏好…", go(Task::Ask(Critical::ResetSite)));
                    }
                    m.tool(Tool::History);
                    m.tool(Tool::Library);
                    m.tool(Tool::Passwords);
                } else {
                    if origin.is_some() {
                        m.toggle(
                            "自动拒绝此来源的新权限提示",
                            cfg.is_some_and(|s| s.deny),
                            go(Task::BlockPrompts),
                        );
                        if let Some(s) = state.filter(|s| !s.permission.is_empty()) {
                            m.explain(s.permission.clone(), Tone::Subtle)
                        } else {
                            m.label("内核可能记住已允许的权限。自动拒绝提示不会撤回已有权限。")
                        }
                        m.button("✓", "检查本站权限", "管理", go(Task::CheckPermissions));
                    }
                    if scope.len() > 1 {
                        m.section(format!("环境设置 · {} 个工作区共用", scope.len()));
                    } else {
                        m.section("当前环境设置");
                    }
                    let block = policy.and_then(|p| p.third_party);
                    m.button(
                        "◉",
                        "第三方 Cookie",
                        match block {
                            None => "默认",
                            Some(true) => "阻止",
                            _ => "允许",
                        },
                        go(Task::Ask(Critical::ThirdParty(!block.unwrap_or(false)))),
                    );
                    m.button(
                        "文",
                        "首选网页语言",
                        if policy.and_then(|p| p.english).unwrap_or(false) {
                            "英语"
                        } else {
                            "中文"
                        },
                        go(Task::Language),
                    );
                    if let Some((ok, note)) = c.sites.privacy_state.get(&t.environment) {
                        m.explain(note.clone(), if *ok { Tone::Subtle } else { Tone::Warn })
                    }
                    m.explain(
                        "第三方限制可能影响嵌入登录。语言偏好不更改系统地区与时区。",
                        Tone::Subtle,
                    );
                    m.button(
                        "▤",
                        "查看授权与清理范围",
                        "管理",
                        go(Task::Go(View::Manage)),
                    );
                    m.button("◫", "本机资料与外发记录", "用量", go(Task::Measure));
                    m.section("其他访问");
                    m.tool(Tool::Filter);
                    m.tool(Tool::Scripts);
                    m.tool(Tool::Agent);
                    m.tool(Tool::Library);
                }
            }
            Tool::Media => {
                if origin.is_none() {
                    m.label("先打开包含视频或音频的普通网页");
                    return;
                }
                let media = state.map(|s| s.media).unwrap_or_default();
                let playing = state.is_some_and(|s| s.player.playing);
                let pip = state.is_some_and(|s| s.pip);
                if !state.is_some_and(|s| s.media_seen) {
                    m.explain(
                        "主文档中尚未发现媒体。跨站播放器可能需要在网页内操作。",
                        Tone::Subtle,
                    )
                } else if let Some(s) = state {
                    let p = &s.player;
                    if let Some(problem) = p.problem() {
                        m.explain(problem, Tone::Bad)
                    }
                    if p.protected && !tab.act.restricted {
                        m.explain(
                            "检测到受保护的媒体，是否可播放由站点和设备决定。",
                            Tone::Warn,
                        )
                    }
                    if p.count > 1 {
                        m.section(format!("播放器  {} / {}", p.index, p.count));
                        m.keys([
                            ("下一个播放器", go(Task::Playback(Player::Next)), false),
                            (
                                "暂停其他播放",
                                go(Task::Playback(Player::PauseOthers)),
                                false,
                            ),
                        ]);
                        if s.active && !playing {
                            m.label("此页还有其他媒体在播放")
                        }
                    }
                }
                let play = if playing { "暂停" } else { "播放" };
                let pip_label = if pip { "收回小窗" } else { "画中画" };
                let mute = if tab.act.muted {
                    "取消静音"
                } else {
                    "静音"
                };
                let toggle = Task::Playback(if playing { Player::Pause } else { Player::Play });
                let can_pip = pip || !tab.act.restricted;
                if lumen {
                    if can_pip {
                        m.keys([
                            (play, go(toggle), playing),
                            (pip_label, go(Task::Pip), pip),
                            (mute, go(Task::Mute), tab.act.muted),
                        ]);
                    } else {
                        m.keys([
                            (play, go(toggle), playing),
                            (mute, go(Task::Mute), tab.act.muted),
                        ]);
                    }
                    m.section(format!("音量  {}%", media.volume));
                    m.progress(media.volume as f32 / 100., Tone::Accent);
                } else {
                    m.button(
                        if playing { "Ⅱ" } else { "▶" },
                        play,
                        if playing {
                            "媒体正在播放"
                        } else {
                            "已暂停"
                        },
                        go(toggle),
                    );
                    if can_pip {
                        m.button("▣", pip_label, "原页保留", go(Task::Pip));
                    }
                    m.button("♪", mute, format!("音量 {}%", media.volume), go(Task::Mute));
                }
                m.keys([
                    ("− 10%", go(Task::Adjust(-10, 0)), false),
                    ("+ 10%", go(Task::Adjust(10, 0)), false),
                    (
                        "字幕",
                        go(Task::Playback(Player::Captions)),
                        state.is_some_and(|s| s.captions),
                    ),
                ]);
                if let Some(s) = state
                    && s.player.captions > 1
                {
                    m.button(
                        "文",
                        "下一条字幕轨",
                        format!("{} / {}", media.subtitle.unwrap_or(0), s.player.captions),
                        go(Task::Playback(Player::CaptionNext)),
                    );
                }
                if let Some(s) = state
                    && s.player.duration > 0
                {
                    let p = &s.player;
                    m.button(
                        "↻",
                        "刷新进度",
                        format!(
                            "{} / {}",
                            media::clock(p.position),
                            media::clock(p.duration)
                        ),
                        go(Task::Playback(Player::Inspect)),
                    );
                    m.keys([
                        ("后退 10 秒", go(Task::Playback(Player::Earlier)), false),
                        ("前进 10 秒", go(Task::Playback(Player::Later)), false),
                    ]);
                    if !env.private && !p.protected && !tab.act.restricted {
                        let saved = cfg.and_then(|s| s.bookmark);
                        if let Some(mark) = saved.filter(|v| {
                            v.key == media::key(&tab.url)
                                && v.index == p.index
                                && v.duration == p.duration
                        }) {
                            m.button(
                                "▶",
                                "从记录处继续",
                                media::clock(mark.position),
                                go(Task::ResumeMedia),
                            );
                        }
                        if tab.transient.is_none() {
                            m.key(
                                if saved.is_some() {
                                    "用当前进度替换本站记录"
                                } else {
                                    "记住此处进度"
                                },
                                go(Task::MarkMedia),
                            );
                            if saved.is_some() {
                                m.key("清除本站进度", go(Task::ForgetMedia))
                            }
                        }
                    }
                }
                m.section(format!("播放速度  {}×", media.rate as f32 / 100.));
                m.chips(
                    [50, 75, 100, 125, 150, 175, 200, 250]
                        .into_iter()
                        .map(|rate| {
                            (
                                format!("{}×", rate as f32 / 100.),
                                go(Task::Speed(rate)),
                                media.rate == rate,
                            )
                        })
                        .collect(),
                    4,
                );
                if !env.private && tab.transient.is_none() && !tab.act.restricted {
                    let saved = cfg.and_then(|s| s.media);
                    m.toggle(
                        "记住本站音量、倍速和字幕",
                        saved.is_some(),
                        go(Task::Remember),
                    );
                    m.toggle(
                        "切走时尝试画中画，回来时收起",
                        cfg.is_some_and(|s| s.auto_pip),
                        go(Task::Follow),
                    );
                    if let Some(p) = saved {
                        m.label(format!(
                            "下次使用  {}%  ·  {}×{}",
                            p.volume,
                            p.rate as f32 / 100.,
                            match p.subtitle {
                                Some(0) => "  ·  关字幕".into(),
                                Some(n) => format!("  ·  字幕 {n}"),
                                None => String::new(),
                            }
                        ));
                        if p != media && state.is_some_and(|s| s.media_seen) {
                            m.key("更新为当前设置", go(Task::SaveMedia))
                        }
                    }
                    if let Some(site) = cfg.filter(|s| s.auto_pip) {
                        if site.quiet_until <= now() {
                            m.key("今天不再提示自动悬浮失败", go(Task::QuietToday))
                        } else {
                            m.label("今天已关闭自动悬浮失败提示")
                        }
                    }
                }
                if let Some(s) = state
                    && s.pip
                    && s.player.pip.0 > 0
                {
                    m.label(format!("悬浮窗口  {} × {}", s.player.pip.0, s.player.pip.1));
                }
                m.explain(
                    "优先控制上次主动选择的媒体。进度仅在你选择后记录。字幕、自动悬浮和画中画位置受播放器与系统限制。",
                    Tone::Subtle,
                );
            }
            Tool::Filter => {
                let f = c.configured_filter(t.environment);
                let paused = c.sites.paused.contains(&t.environment);
                if frame.view == View::EditFilter {
                    m.section("拦截域名");
                    m.input(Field::Site(0));
                    m.section("不拦截这些网站下的请求");
                    m.input(Field::Site(6));
                    m.keys([
                        ("填入示例", go(Task::Example), false),
                        ("检查并保存", go(Task::SaveFilter), true),
                    ]);
                    m.primary = Some(go(Task::SaveFilter));
                    m.explain("拦截栏接受完整域名、hosts 和 ||域名^，含子域。@@||域名^ 只放行发往该域的资源。网站例外仅按发起请求的网站判断。未识别的规则不更新。",Tone::Subtle);
                    m.line();
                    m.section("按资源与路径过滤");
                    m.explain("例如 block:script:ads.example.com:^/video/ 或 strip:utm_source:news.example.com:^/ 。只改写可识别的 GET 子资源统计参数。",Tone::Subtle);
                    m.section("本页子资源 · 草稿试算");
                    m.label("输入域名或类型加网址，如 script https://ads.example.com/video/a.js");
                    m.input(Field::Site(9));
                    m.key("试算一次，不联网", go(Task::ProbeFilter));
                    if let Some(result) = &frame.probe {
                        m.explain(result, Tone::Accent);
                    }
                    m.label("按启用后的草稿与本站授权计算。修改后需再次试算。");
                    m.line();
                    m.input(Field::Site(7));
                    m.keys([
                        ("选本机文件", go(Task::Choose(7)), false),
                        ("读入编辑区", go(Task::ReadFilter), false),
                    ]);
                } else {
                    let n = state.map_or(0, |s| s.blocked);
                    let packs = c
                        .sites
                        .book
                        .policy(t.environment)
                        .into_iter()
                        .flat_map(|p| p.items.iter())
                        .filter(|p| {
                            !p.active.network.is_empty()
                                && p.grants.values().any(|v| v.network_expiry > now())
                        })
                        .count();
                    let label = if paused {
                        "此轮已暂停"
                    } else if f.on || packs > 0 {
                        "正在拦截"
                    } else {
                        "未启用"
                    };
                    m.section(format!("{label}  ·  本页拦截 {n} 次"));
                    m.label(format!(
                        "{} 条规则  ·  {} 个网站例外  ·  {} 个资源例外",
                        f.blocked.len() + f.advanced.len(),
                        f.exceptions.len(),
                        f.resource_exceptions.len()
                    ));
                    if env.private {
                        m.label("临时页面不记录被拦截的域名");
                        return;
                    }
                    m.toggle("为此环境启用域名拦截", f.on, go(Task::ToggleFilter));
                    if packs > 0 {
                        m.label(format!(
                            "另有 {packs} 项扩展已按站授权。网站例外与本轮暂停同样适用。"
                        ));
                        m.tool(Tool::Extensions);
                    }
                    if let Some(h) = rules::host(&tab.url) {
                        let skipped = f.exceptions.iter().any(|d| rules::matches_host(d, &h));
                        m.toggle("将本站设为例外", skipped, go(Task::ToggleException));
                    }
                    m.button(
                        "✎",
                        "编辑与导入规则",
                        "本地文本",
                        go(Task::Go(View::EditFilter)),
                    );
                    if f.on || packs > 0 || paused {
                        m.button(
                            "Ⅱ",
                            if paused {
                                "恢复本轮拦截"
                            } else {
                                "暂停到本次退出"
                            },
                            "不改规则",
                            go(Task::PauseFilter),
                        )
                    }
                    if c.sites
                        .book
                        .policy(t.environment)
                        .and_then(|p| p.previous.as_ref())
                        .is_some()
                    {
                        m.key("恢复上次规则", go(Task::UndoFilter))
                    }
                    if let Some(live) = state.filter(|s| !s.hosts.is_empty()) {
                        m.section("本页最近命中");
                        for host in &live.hosts {
                            m.label(host)
                        }
                    }
                    m.explain(
                        "先核对线路，再检查网站例外与子资源域名。主文档不拦截，已加载内容需刷新。",
                        Tone::Subtle,
                    );
                    if origin.is_some() {
                        m.key("重新加载原网页", go(Task::Reload))
                    }
                }
            }
            Tool::Scripts | Tool::Extensions => self.bundle_panel(c, t, frame, m, tool, lumen),
            _ => {}
        }
    }

    fn bundle_panel(
        &self,
        c: &Core,
        t: Target,
        frame: &Frame,
        m: &mut Panel,
        tool: Tool,
        lumen: bool,
    ) {
        let ext = tool == Tool::Extensions;
        let go = |task| intent(t, tool, task);
        let env = t.environment;
        let origin = frame.origin.as_deref();
        let items = c
            .sites
            .book
            .policy(env)
            .map_or(&[][..], |p| p.items.as_slice());
        let tab = c.b.tab(t.tab).unwrap();
        let field = if ext { 8 } else { 4 };
        match frame.view {
            View::DarkMode => {
                let Some(origin) = origin else {
                    m.label("请在普通网页中设置暗色");
                    return;
                };
                let base = c.sites.book.policy(env).is_some_and(|p| p.dark);
                let local = c.sites.book.site(env, origin).and_then(|p| p.dark);
                m.section("网页暗色");
                m.toggle("仅切换当前页", tab.act.dark, go(Task::DarkPage));
                m.explain(
                    "与浏览器外观分开。月亮按钮仅切换当前页，刷新时按下方设置显示。",
                    Tone::Subtle,
                );
                m.section("新网页与刷新后的页面");
                m.toggle("此环境默认使用暗色", base, go(Task::DarkDefault));
                m.label("此网站");
                m.keys([
                    ("随环境", go(Task::DarkSite(None)), local.is_none()),
                    ("暗色", go(Task::DarkSite(Some(true))), local == Some(true)),
                    (
                        "原配色",
                        go(Task::DarkSite(Some(false))),
                        local == Some(false),
                    ),
                ]);
                m.explain("保留已有深色背景与系统高对比度显示。不反转图片、视频和内嵌网页。若网页限制改色或有文字难以看清，可选原配色。",Tone::Subtle);
            }
            View::Look => {
                let look = &frame.look;
                let size = if look.size == 0 {
                    "原字号".into()
                } else {
                    format!("{} px", look.size)
                };
                let width = if look.width == 0 {
                    "原宽度".into()
                } else {
                    format!("{} px", look.width)
                };
                m.section(format!("即时预览  ·  {size}  ·  {width}"));
                m.keys([
                    ("字小", go(Task::Tune(-2, 0)), false),
                    ("字大", go(Task::Tune(2, 0)), false),
                    ("窄", go(Task::Tune(0, -80)), false),
                    ("宽", go(Task::Tune(0, 80)), false),
                ]);
                m.section("隐藏元素");
                m.key("回到网页点选元素", go(Task::Pick));
                if let Some(pick) = c.sites.live.get(&t).and_then(|s| s.pick.as_ref()) {
                    m.label(pick);
                    m.keys([
                        ("采用选中项", go(Task::Adopt), true),
                        ("忽略", go(Task::IgnorePick), false),
                    ]);
                }
                m.input(Field::Site(5));
                m.keys([
                    ("轮廓预览", go(Task::Preview), false),
                    ("隐藏此项", go(Task::Hide), false),
                ]);
                for (n, selector) in look.hidden.iter().enumerate() {
                    m.button("↶", selector, "恢复", go(Task::Restore(n)))
                }
                m.keys([
                    ("恢复原网页", go(Task::ResetLook), false),
                    ("保存本站排版", go(Task::SaveLook), true),
                ]);
                m.explain("预览仅留在本页。刷新可撤销未保存的调整。", Tone::Subtle);
            }
            View::Add => {
                m.section(if frame.updating.is_some() {
                    "选择替换内容"
                } else {
                    "从本机安装"
                });
                m.input(Field::Site(field));
                m.keys([
                    ("选择文件", go(Task::Choose(field)), false),
                    ("核对内容", go(Task::Import), true),
                ]);
                m.primary = Some(go(Task::Import));
                if ext {
                    m.explain("请选择本机 CRX3 或解包目录内的 manifest.json。签名包先核验公钥与内容。旧主题可选择颜色和背景，另行预览。不会联网安装或更新。",Tone::Subtle);
                } else {
                    m.explain(
                        "支持 .user.js、.js 和 .css。多行脚本请从 UTF-8 文件读入以保留换行。",
                        Tone::Subtle,
                    );
                    m.line();
                    m.section("直接编写");
                    m.input(Field::Site(1));
                    m.input(Field::Site(3));
                    m.key("核对页面样式", go(Task::Inline(true)));
                    m.input(Field::Site(2));
                    m.key("核对可执行代码", go(Task::Inline(false)));
                }
            }
            View::Review => {
                if let Some(offer) = &frame.theme {
                    offer.panel(m, t, tool, lumen);
                } else if let Some(b) = &frame.incoming {
                    describe(m, b);
                    source_links(m, b, None, t, tool);
                    if let Some((id, generation)) = frame.updating {
                        let Some(old) = items
                            .iter()
                            .find(|v| v.id == id && v.generation == generation)
                        else {
                            m.explain("原项目已更新或移除，请重新选择。", Tone::Warn);
                            return;
                        };
                        changes(m, &old.active, b);
                        if let Err(reason) = b.can_replace(&old.active) {
                            m.explain(reason, Tone::Warn);
                            return;
                        }
                    }
                    if b.blocked.is_empty() {
                        if b.signature.is_none() {
                            m.explain("本机内容未核验开发者签名，请自行核对来源。", Tone::Warn)
                        }
                        m.explain(
                            "安装后默认停用，需逐站授权。更新会撤销旧授权，保留上一版及其存储。",
                            Tone::Warn,
                        );
                        m.action(
                            if frame.updating.is_some() {
                                "核对更新范围"
                            } else {
                                "安装为停用状态"
                            },
                            go(Task::Ask(Critical::Install)),
                        );
                    }
                } else {
                    m.label("请重新选择安装内容")
                }
            }
            View::Code(id, index, requested) => {
                let package = match id {
                    Some(number) => items
                        .iter()
                        .find(|item| item.id == number)
                        .map(|item| &item.active),
                    None => frame.incoming.as_ref(),
                };
                let Some(package) = package else {
                    m.label("内容已变更，请重新选择");
                    return;
                };
                let Some((label, source)) = package.sources().into_iter().nth(index) else {
                    m.label("原文件已改变，请重新选择");
                    return;
                };
                let pages = source.chars().count().div_ceil(960).max(1);
                let page = requested.min(pages - 1);
                let jump = |next| go(Task::Go(View::Code(id, index, next)));
                m.section(format!("{label}  ·  第 {} / {pages} 页", page + 1));
                m.label("仅供阅读，双向和不可见控制字符以转义形式标记");
                let mut excerpt = String::new();
                for ch in source.chars().skip(page * 960).take(960) {
                    match ch {
                        '\n' | '\t' => excerpt.push(ch),
                        '\r' => {}
                        '\u{061c}'
                        | '\u{200b}'..='\u{200f}'
                        | '\u{202a}'..='\u{202e}'
                        | '\u{2060}'..='\u{206f}'
                        | '\u{feff}' => excerpt.extend(ch.escape_unicode()),
                        c if c.is_control() => excerpt.extend(c.escape_unicode()),
                        _ => excerpt.push(ch),
                    }
                }
                m.paragraph(excerpt);
                if page > 0 {
                    m.key("上一页", jump(page - 1))
                }
                if page + 1 < pages {
                    m.action("下一页", jump(page + 1))
                }
            }
            View::Item(id) | View::Source(id) => {
                let Some(item) = c.sites.book.item(env, id) else {
                    m.label("此项目已移除");
                    return;
                };
                let b = &item.active;
                if matches!(frame.view, View::Source(_)) {
                    describe(m, b);
                    m.key("复制 SHA-256", go(Task::CopyHash(id)));
                    source_links(m, b, Some(id), t, tool);
                    return;
                }
                m.section(format!("{}  ·  {}", b.title, item.version()));
                if let Some(addon) = &b.addon
                    && !tab.act.restricted
                {
                    if addon.popup.is_some() {
                        m.button(
                            "▣",
                            "打开扩展弹窗",
                            "仅本机",
                            go(Task::Ask(Critical::OpenAddon(id, false))),
                        );
                    }
                    if addon.options.is_some() {
                        m.button(
                            "⚙",
                            "扩展选项",
                            "独立页面",
                            go(Task::Ask(Critical::OpenAddon(id, true))),
                        );
                    }
                    m.explain(
                        if origin.is_some() {
                            "保存的设置仅用于此环境、此扩展与当前网站。打开面板不会授予网页访问权。"
                        } else {
                            "当前没有普通网页，关闭面板后不会保留本次设置。"
                        },
                        Tone::Subtle,
                    );
                }
                if let Some(sig) = &b.signature
                    && sig.id.len() == 32
                    && sig.id.bytes().all(|v| (b'a'..=b'p').contains(&v))
                {
                    m.button(
                        "↗",
                        "按扩展 ID 查看商店记录",
                        "新标签页",
                        Intent::Navigate(
                            format!("https://chromewebstore.google.com/detail/{}", sig.id),
                            true,
                        ),
                    );
                }
                if let Some(site) = origin {
                    if !b.network.is_empty() {
                        m.section(format!("静态拦截  ·  {} 个域名", b.network.len()));
                        if !item
                            .grants
                            .get(site)
                            .is_some_and(|g| g.network_expiry > now())
                        {
                            m.button(
                                "✓",
                                "允许本站拦截",
                                "30 天",
                                go(Task::Ask(Critical::Network(
                                    id,
                                    rules::origin_key(site),
                                    true,
                                ))),
                            );
                        }
                    }
                    if b.matches_url(&tab.url) && b.blocked.is_empty() {
                        for (script, label, exists) in [
                            (false, "样式", !b.css.is_empty()),
                            (true, "代码", !b.js.is_empty()),
                        ] {
                            if !exists {
                                continue;
                            }
                            let allowed = item.may_run(&tab.url, script, now());
                            let title = if allowed {
                                format!("{label} · 已授权本站")
                            } else {
                                format!("{label} · 未授权")
                            };
                            m.status(title, if allowed { Tone::Good } else { Tone::Subtle });
                            if tab.act.restricted {
                                continue;
                            }
                            m.keys([
                                (
                                    "只在本页运行",
                                    go(Task::Ask(Critical::Authorize {
                                        item: id,
                                        script,
                                        always: false,
                                    })),
                                    false,
                                ),
                                (
                                    "本站 30 天",
                                    go(Task::Ask(Critical::Authorize {
                                        item: id,
                                        script,
                                        always: true,
                                    })),
                                    allowed,
                                ),
                            ]);
                        }
                    } else if !b.js.is_empty() || !b.css.is_empty() {
                        m.status("当前网址未命中，或需要未支持的能力", Tone::Warn)
                    }
                    if let Some(consent) = item.grants.get(site) {
                        m.label(consent.describe(now()));
                    }
                } else {
                    m.label("从普通网页打开后可按站授权")
                }
                m.button(
                    "⌗",
                    "查看来源、权限与内容",
                    b.kind.label(),
                    go(Task::Go(View::Source(id))),
                );
                m.button("↻", "从本机更新", "需重新授权", go(Task::Update(id)));
                if let Some(prev) = &item.previous {
                    m.button(
                        "↶",
                        "恢复其他版本",
                        &prev.version,
                        go(Task::Ask(Critical::Rollback(id))),
                    )
                }
                if !item.grants.is_empty() {
                    m.section("已授权来源");
                    for (site, grant) in &item.grants {
                        m.label(format!("{site} · {}", grant.describe(now())));
                        grant_controls(m, t, tool, id, site, grant)
                    }
                    m.danger(
                        "停用并撤销所有来源授权…",
                        go(Task::Ask(Critical::Revoke(id))),
                    );
                }
                if !item.store.is_empty() || !item.previous_store.is_empty() {
                    m.danger(
                        "清理此项的独立存储…",
                        go(Task::Ask(Critical::ClearStore(id))),
                    )
                }
                m.danger("从浏览器移除…", go(Task::Ask(Critical::Remove(id))));
                if origin.is_some() {
                    m.key("刷新原页", go(Task::Reload))
                }
            }
            _ => {
                if !ext && origin.is_some() {
                    offers::panel(c, t, m);
                    let picked = c.sites.live.get(&t).is_some_and(|s| s.pick.is_some());
                    m.button(
                        "✧",
                        if picked {
                            "查看选中元素"
                        } else {
                            "调整这个网站"
                        },
                        "字号 · 宽度 · 隐藏",
                        go(Task::Go(View::Look)),
                    );
                    m.button(
                        "◐",
                        "网页暗色",
                        if tab.act.dark {
                            "当前页已开启"
                        } else {
                            "原配色"
                        },
                        go(Task::Go(View::DarkMode)),
                    );
                }
                let title = if ext {
                    "添加扩展或主题"
                } else {
                    "添加脚本或样式"
                };
                if lumen {
                    m.keys([
                        (title, go(Task::Go(View::Add)), true),
                        (
                            if ext { "用户脚本" } else { "扩展" },
                            Intent::Tool(if ext { Tool::Scripts } else { Tool::Extensions }),
                            false,
                        ),
                    ]);
                } else {
                    m.button("＋", title, "本机", go(Task::Go(View::Add)))
                }
                if ext {
                    m.button(
                        "↗",
                        "浏览 Chrome 应用商店",
                        "官网",
                        Intent::Navigate("https://chromewebstore.google.com/".into(), true),
                    );
                    m.explain(
                        "上方列出的服务可在各自详情中从官方商店获取。其他扩展请从本机选择安装包并核对权限。",
                        Tone::Subtle,
                    );
                } else if url::Url::parse(&tab.url)
                    .is_ok_and(|u| u.path().to_ascii_lowercase().ends_with(".user.js"))
                {
                    m.explain(
                        "识别到用户脚本地址。可先另存文件，再从本机核对代码和匹配范围。",
                        Tone::Subtle,
                    )
                }
                let current = items
                    .iter()
                    .filter(|p| (p.active.kind == Kind::Manifest) == ext)
                    .collect::<Vec<_>>();
                m.section(format!("此环境 · {} 项", current.len()));
                for p in current {
                    let status = if !p.active.blocked.is_empty() {
                        "受限"
                    } else if p.may_run(&tab.url, true, now())
                        || p.may_run(&tab.url, false, now())
                        || origin
                            .and_then(|s| p.grants.get(s))
                            .is_some_and(|g| g.network_expiry > now())
                    {
                        "已启用"
                    } else if p.grants.is_empty() {
                        "停用"
                    } else {
                        "其他站"
                    };
                    m.button(
                        if ext { "◇" } else { "⌗" },
                        &p.active.title,
                        status,
                        go(Task::Go(View::Item(p.id))),
                    );
                }
                if ext {
                    m.explain("CEF 158 · Alloy。支持部分内容脚本、静态拦截规则和本机面板。工作线程随面板关闭，暂不支持常驻后台。",Tone::Subtle);
                    m.tool(Tool::Filter);
                } else {
                    m.explain(
                        "样式与代码分开授权。按协议、主机和端口生效。普通网页没有原生管理接口。",
                        Tone::Subtle,
                    )
                }
                if !lumen {
                    m.tool(if ext { Tool::Scripts } else { Tool::Extensions })
                }
            }
        }
    }
}

fn source_links(m: &mut Panel, bundle: &Bundle, id: Option<Id>, t: Target, tool: Tool) {
    for (index, (label, text)) in bundle.sources().into_iter().enumerate() {
        if !text.is_empty() {
            m.button(
                "⌗",
                format!("查看{label}"),
                format!("{} 字节", text.len()),
                intent(t, tool, Task::Go(View::Code(id, index, 0))),
            );
        }
    }
}

fn changes(m: &mut Panel, old: &Bundle, new: &Bundle) {
    m.section("与当前安装版本比较");
    m.paragraph(format!(
        "{}  ·  {} → {}\n原校验 {}…",
        old.title,
        old.version,
        new.version,
        &old.digest[..16]
    ));
    let mut changed = false;
    for (label, before, after) in [
        ("新增接口", &old.grants, &new.grants),
        ("取消接口", &new.grants, &old.grants),
        ("新增匹配", &old.matches, &new.matches),
        ("取消匹配", &new.matches, &old.matches),
        ("减少排除", &new.excluded, &old.excluded),
        ("新增排除", &old.excluded, &new.excluded),
        ("新增拦截", &old.network, &new.network),
        ("取消拦截", &new.network, &old.network),
    ] {
        let diff = after
            .iter()
            .filter(|s| !before.contains(s))
            .map(String::as_str)
            .collect::<Vec<_>>();
        if !diff.is_empty() {
            m.explain(format!("{label}  {}", diff.join("、")), Tone::Warn);
            changed = true;
        }
    }
    if old.timing != new.timing {
        m.explain(
            format!("执行时机  {} → {}", old.timing, new.timing),
            Tone::Warn,
        );
        changed = true;
    }
    if !changed {
        m.label("声明的接口、范围和时机未变化")
    }
    if old.version == new.version && old.digest != new.digest {
        m.explain("版本号相同，内容或来源不同，请核对文件。", Tone::Warn)
    }
}

fn limited_apis(m: &mut Panel, b: &Bundle) {
    offers::explain(m, b);
    if b.grants.iter().any(|v| {
        matches!(
            v.as_str(),
            "GM_xmlhttpRequest" | "GM.xmlHttpRequest" | "GM.xmlhttpRequest"
        )
    }) {
        m.explain("GM 请求仅可匿名读取同一来源。只接受 GET，不带账号、Cookie、自定义请求头，不跟随跳转。每次运行最多 6 项，单项 256 KiB，合计 512 KiB。",Tone::Warn);
    }
    if b.grants
        .iter()
        .any(|v| matches!(v.as_str(), "GM_cookie" | "GM.cookie"))
    {
        m.explain("GM Cookie 仅兼容脚本自己的偏好。按脚本版本和本站隔离，不读取、不写入或发送网站 Cookie，不能用于登录。",Tone::Warn);
    }
}
fn describe(m: &mut Panel, b: &Bundle) {
    m.section(format!("{}  ·  {}", b.title, b.version));
    m.label(format!("{}  ·  {}", b.source, b.kind.label()));
    if let Some(sig) = &b.signature {
        m.status(
            if sig.publisher {
                "已核验开发者与商店发布签名"
            } else {
                "已核验开发者签名"
            },
            Tone::Accent,
        );
        m.paragraph(format!(
            "扩展 ID  {}\n原包 SHA-256  {}",
            sig.id, sig.image_hash
        ));
        m.explain(
            "签名只能核对该文件及其公钥。未检查当前上架状态或内容安全。",
            Tone::Subtle,
        )
    }
    if !b.description.is_empty() {
        m.paragraph(b.description.clone())
    }
    if !b.network.is_empty() {
        m.section("可按站点授权的子资源阻止列表");
        m.paragraph(b.network.join("、"));
        m.explain(
            "仅阻止上述域名及子域，不改变跳转、请求头或站点登录。",
            Tone::Subtle,
        );
    }
    if let Some(addon) = &b.addon {
        let mut modes = vec![];
        if addon.popup.is_some() {
            modes.push("扩展弹窗")
        }
        if addon.options.is_some() {
            modes.push("选项页")
        }
        if addon.worker.is_some() {
            modes.push("随面板启停的独立工作线程")
        }
        m.paragraph(modes.join(" · "));
        m.explain(
            "兼容模式只在本机运行，未开放网络、网页控制与常驻后台。部分 Chrome 接口不可用。",
            Tone::Subtle,
        )
    }
    if !b.matches.is_empty() {
        m.paragraph(format!(
            "匹配 {}\n排除 {}",
            b.matches.join("、"),
            if b.excluded.is_empty() {
                "无".into()
            } else {
                b.excluded.join("、")
            }
        ));
        m.label(match b.timing.as_str() {
            "document-idle" => "载入完成后稍候执行",
            "document-end" => "载入完成时执行",
            _ => "未支持此执行时机",
        });
    }
    m.paragraph(if b.grants.is_empty() {
        "无附加接口".into()
    } else {
        format!("请求 {}", b.grants.join("、"))
    });
    limited_apis(m, b);
    m.paragraph(format!("SHA-256  {}", b.digest));
    if !b.blocked.is_empty() {
        m.explain(
            format!("未安装。该项目要求 {}", b.blocked.join("、")),
            Tone::Warn,
        )
    }
}
pub(super) fn grant_controls(
    m: &mut Panel,
    t: Target,
    tool: Tool,
    id: Id,
    site: &str,
    grant: &rules::Consent,
) {
    if grant.network_expiry > now() {
        m.key(
            "撤销拦截授权",
            intent(
                t,
                tool,
                Task::Ask(Critical::Network(id, rules::origin_key(site), false)),
            ),
        );
    }
    for (script, label) in [(true, "撤销代码授权"), (false, "撤销样式授权")] {
        if grant.expiry(script) > now() {
            m.key(
                label,
                intent(
                    t,
                    tool,
                    Task::Ask(Critical::RevokeOrigin(id, rules::origin_key(site), script)),
                ),
            );
        }
    }
}
fn confirmation(
    c: &Core,
    m: &mut Panel,
    t: Target,
    tool: Tool,
    (ticket, decision): (Id, Critical),
    origin: &str,
    frame: &Frame,
) {
    let go = |task| intent(t, tool, task);
    let item = |id| {
        c.sites
            .book
            .item(t.environment, id)
            .map(|v| v.active.title.as_str())
            .unwrap_or("此项目")
    };
    m.section("请核对本次影响");
    let text = match decision {
        Critical::Offer(request, index) => {
            return offers::review(c, t, (request, index), m, ticket);
        }
        Critical::SetPermission(change) => privacy::permission_question(origin, change),
        Critical::ClearCurrent { cookies: true } => format!(
            "从当前环境移除 {origin} 这个主机的 Cookie，可能影响同主机的其他端口并退出登录。共享上级域名的 Cookie 可能保留。"
        ),
        Critical::ClearCurrent { cookies: false } => format!(
            "从当前环境清理 {origin} 的网页本地存储、IndexedDB、离线缓存和服务工作器。同来源页面将受影响，未同步数据无法撤销。保留 Cookie、书签和主动保存的资料。"
        ),
        Critical::SaveAccount => format!(
            "把「{}」加密保存在当前 Windows 用户和环境。只在 {origin} 内点选使用。若为更新，将替换旧内容。",
            frame.credential.as_ref().map_or("", |v| &v.label)
        ),
        Critical::PromptAgain(key) => {
            let site = c
                .sites
                .book
                .policy(t.environment)
                .and_then(|p| p.origins.keys().find(|s| rules::origin_key(s) == key))
                .map_or("原网站", String::as_str);
            format!("取消对 {site} 的自动拒绝。内核已记住的权限保持原样。")
        }
        Critical::ForgetAccount(id, key) => c
            .sites
            .book
            .policy(t.environment)
            .and_then(|p| {
                p.credentials
                    .iter()
                    .find(|v| v.id == id && rules::origin_key(&v.origin) == key)
            })
            .map_or_else(
                || "原账号已移除".into(),
                |v| {
                    format!(
                        "从此环境移除 {} 的「{}」。不改变网站账号，移除后需要重新登记。",
                        v.origin, v.label
                    )
                },
            ),
        Critical::Fill(id) | Critical::DeleteAccount(id) => {
            let label = c
                .sites
                .book
                .policy(t.environment)
                .and_then(|p| {
                    p.credentials
                        .iter()
                        .find(|v| v.id == id && v.origin == origin)
                })
                .map_or("此账号", |v| v.label.as_str());
            if matches!(decision, Critical::Fill(_)) {
                format!(
                    "将「{label}」的账号与密码填写到 {origin} 的登录表单。网站可以读取填写后的内容。浏览器不提交表单。"
                )
            } else {
                format!("从当前环境移除 {origin} 的「{label}」。不改变网站账号，此设置无法撤销。")
            }
        }
        Critical::Clear { cookies, cache } => {
            let names =
                c.b.workspaces
                    .iter()
                    .filter(|w| w.environment == t.environment)
                    .map(|s| s.name.clone())
                    .collect::<Vec<_>>();
            format!(
                "清理整个环境的{}{}。共用此环境的工作区包括 {}。{}保留站点本地存储、书签、摘录、下载记录和磁盘文件。",
                if cookies { " Cookie" } else { "" },
                if cache { " HTTP 缓存" } else { "" },
                names.join("、"),
                if cookies { "可能退出登录。" } else { "" }
            )
        }
        Critical::Network(id, key, enable) => {
            let entry = c.sites.book.item(t.environment, id);
            if enable {
                format!(
                    "允许「{}」在 {origin} 阻止以下域名及子域的子资源请求 30 天。可能影响网页加载，可在扩展或隐私中心撤销。\n{}",
                    item(id),
                    entry.map_or_else(String::new, |p| p.active.network.join("、"))
                )
            } else {
                let site = entry
                    .and_then(|p| p.grants.keys().find(|s| rules::origin_key(s) == key))
                    .map_or("已过期来源", String::as_str);
                format!(
                    "撤销「{}」在 {site} 的子资源拦截授权。刷新页面可重新加载此前被阻止的资源。",
                    item(id)
                )
            }
        }
        Critical::OpenAddon(id, options) => format!(
            "打开「{}」的{}。仅在此窗口内运行本机扩展代码，关闭时结束工作线程。{}请勿在扩展页面输入账号或密码。",
            item(id),
            if options { "选项页" } else { "弹窗" },
            if frame.origin.is_some()
                && c.sites.book.item(t.environment, id).is_some_and(|p| p
                    .active
                    .grants
                    .iter()
                    .any(|g| g == "storage"))
            {
                format!("允许读取此扩展在 {origin} 的独立设置，点保存后才写入。")
            } else {
                "本次不保留修改。".to_owned()
            }
        ),
        Critical::Install => format!(
            "{}「{}」。安装后默认停用，保留本机源文件。",
            if frame.updating.is_some() {
                "替换并清除旧授权，旧存储随保留版本隔离，新版本从空存储开始"
            } else {
                "添加"
            },
            frame.incoming.as_ref().map_or("", |b| b.title.as_str())
        ),
        Critical::Remove(id) => format!(
            "移除「{}」、历史版本、独立存储与全部授权。外部源文件保持原样。",
            item(id)
        ),
        Critical::Rollback(id) => {
            format!("切换「{}」至保留版本并清除全部授权，需重新核对。", item(id))
        }
        Critical::Revoke(id) => format!(
            "撤销「{}」所有网站的授权。已在页面中产生的变化需刷新后清除。",
            item(id)
        ),
        Critical::RevokeOrigin(id, key, script) => {
            let site = c
                .sites
                .book
                .item(t.environment, id)
                .and_then(|v| v.grants.keys().find(|s| rules::origin_key(s) == key))
                .map_or("已过期来源", String::as_str);
            format!(
                "撤销「{}」在 {site} 的{}授权。刷新已打开的网页可清理原运行内容。",
                item(id),
                if script { "代码" } else { "样式" }
            )
        }
        Critical::RevokeSite => {
            format!("移除 {origin} 的脚本、样式和扩展拦截授权。已加载的内容可在刷新后移除。")
        }
        Critical::ResetSite => {
            format!("还原 {origin} 的权限拒绝、播放、排版与悬浮偏好。保留已安装的脚本和独立授权。")
        }
        Critical::ClearStore(id) => format!(
            "清除「{}」在此环境内各个授权来源的独立存储，不修改外部文件。",
            item(id)
        ),
        Critical::ThirdParty(block) => if block {
            "在此环境阻止第三方 Cookie。嵌入登录可能需要例外，修改后请刷新网页。"
        } else {
            "在此环境允许第三方 Cookie，会增加跨网站跟踪的可能性。"
        }
        .into(),
        Critical::Authorize {
            item: id,
            script,
            always,
        } => format!(
            "允许「{}」{}在 {} 运行{}。{}\n{}",
            item(id),
            if always {
                "未来 30 天自动"
            } else {
                "仅本次"
            },
            origin,
            if script { "代码" } else { "样式" },
            if script {
                "它可读取或修改网页、触发页面动作和发起网络请求。本页运行后将暂停 Agent 接管直至刷新。"
            } else {
                "它可改变页面布局、隐藏内容或加载外部资源。"
            },
            if always {
                "仅在网址匹配时执行，可随时撤销。"
            } else {
                "离开当前文档后不再生效。"
            }
        ),
    };
    m.explain(text, Tone::Warn);
    if let Critical::Authorize {
        item: id,
        script: true,
        ..
    } = decision
        && let Some(package) = c.sites.book.item(t.environment, id)
    {
        limited_apis(m, &package.active);
    }
    m.keys([
        ("取消", go(Task::Reject), false),
        ("确认本次操作", go(Task::Approve(ticket)), true),
    ]);
}
