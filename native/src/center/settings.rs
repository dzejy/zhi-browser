use super::*;
pub const GROUPS: [&str; 7] = [
    "启动与日常",
    "界面",
    "浏览",
    "网络和文件",
    "智能与自动化",
    "安全与管理",
    "系统",
];
pub fn tools(i: usize) -> &'static [Tool] {
    use Tool::*;
    match i {
        0 => &[Windows, Command, Quick, Home],
        1 => &[Style, Theme, Layout, WebPanel],
        2 => &[
            Tabs, Split, Read, Translate, Media, Bookmarks, History, Note, Time,
        ],
        3 => &[Proxy, Downloads, Sniff],
        4 => &[Ai, Agent, Tasks, Rules, Library],
        5 => &[
            Privacy,
            Passwords,
            Filter,
            Extensions,
            Scripts,
            Import,
            Performance,
        ],
        _ => &[Help, Performance],
    }
}
pub const ENTRIES: [&str; 10] = [
    "预览链接",
    "摘录选中文字",
    "翻译选中文字",
    "在小智窗口打开链接",
    "在侧栏打开链接",
    "复制清理后的网址",
    "快捷笔记",
    "阅读此页",
    "在 AI 助手提问",
    "收藏此页",
];
pub const DEFAULT_MENU: [u8; 10] = [0, 3, 4, 1, 2, 133, 134, 135, 136, 137];
pub fn valid_menu(items: &[u8]) -> bool {
    let mut mask = 0;
    if items.len() != ENTRIES.len() {
        return false;
    }
    for id in items {
        let index = (id & 127) as usize;
        if index >= ENTRIES.len() || mask & (1 << index) != 0 {
            return false;
        }
        mask |= 1 << index;
    }
    true
}
pub fn code(items: &[u8]) -> u64 {
    items
        .iter()
        .filter(|id| **id < 128)
        .fold(0u64, |v, id| (v << 4) | (u64::from(*id) + 1))
}
pub fn default_apps(w: &Window) -> Fallible {
    #[cfg(feature = "qa")]
    {
        let _ = w;
        Err("隔离验收不打开系统默认应用".into())
    }
    #[cfg(not(feature = "qa"))]
    {
        let uri: Vec<_> = "ms-settings:defaultapps"
            .encode_utf16()
            .chain([0])
            .collect();
        // SAFETY: literal OS settings URI, NUL-terminated. No file, parameter,
        // registry value or executable is supplied by web or profile content.
        let result = unsafe {
            windows_sys::Win32::UI::Shell::ShellExecuteW(
                crate::shell::hwnd(w) as _,
                std::ptr::null(),
                uri.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1,
            )
        };
        if (result as isize) <= 32 {
            Err("无法打开 Windows 默认应用设置，未更改系统选项".into())
        } else {
            Ok(())
        }
    }
}
fn settings_entries() -> [(usize, &'static str, &'static str, Intent); 14] {
    [
        (
            0,
            "常规与主页",
            "启动 外部链接 打开文件 关联 后台 托盘 锁屏 退出 暂停",
            show(View::Files),
        ),
        (
            0,
            "搜索与地址栏",
            "联网建议 引擎 快捷词 别名",
            at(Sheet::SearchPreferences),
        ),
        (
            0,
            "默认浏览器",
            "系统协议 默认应用 HTTP HTTPS",
            show(View::System),
        ),
        (
            1,
            "首页与导航",
            "新标签 雪山 动画 目录 图标 积雪",
            at(Sheet::Home),
        ),
        (
            1,
            "右键菜单",
            "网页 操作 自定义 顺序 隐藏",
            show(View::Context),
        ),
        (
            2,
            "工作区与身份",
            "环境 账号 容器 会话 登录",
            at(Sheet::Spaces),
        ),
        (
            2,
            "标签和鼠标",
            "双击 手势 滚轮 拖拽",
            at(Sheet::Interactions),
        ),
        (
            4,
            "快捷键与桌面搜索",
            "按键 键盘 热键 冲突",
            at(Sheet::Keyboard),
        ),
        (
            4,
            "命令中心",
            "快捷菜单 超级管理 历史动作",
            show(View::Commands),
        ),
        (
            5,
            "数据迁移",
            "备份 恢复 导入 导出",
            Intent::Tool(Tool::Import),
        ),
        (6, "本地统计", "汇总 计数 停用 清空", show(View::Statistics)),
        (
            6,
            "诊断与版本",
            "状态 内核 故障 更新",
            show(View::Diagnostics),
        ),
        (6, "组件与许可", "第三方 许可证 授权", show(View::Licenses)),
        (6, "全部工具", "打开 旧版 功能", show(View::Directory)),
    ]
}
impl Shell {
    pub fn settings_panel(&self, c: &Core, l: &Layer, m: &mut Panel, cx: &Cx) {
        let b = &c.b;
        let p = &b.prefs;
        let part = l.mode.min(GROUPS.len() - 1);
        let q = self.text(Field::SettingsQuery, cx).trim().to_lowercase();
        m.input(Field::SettingsQuery);
        if !q.is_empty() {
            let mut n = 0;
            for (group, name, tags, item) in settings_entries() {
                if format!("{name} {tags} {}", GROUPS[group])
                    .to_lowercase()
                    .contains(&q)
                {
                    m.button("›", name, GROUPS[group], item);
                    n += 1;
                }
            }
            for t in prefs::all_tools()
                .into_iter()
                .filter(|v| search::matches_tool(*v, &q))
            {
                m.tool(t);
                n += 1;
            }
            if n == 0 {
                m.explain(
                    "没有匹配项。命令目录还能按按键或旧指令名称查找。",
                    Tone::Subtle,
                );
                button(m, "⌘", "命令目录", "", View::Commands)
            }
            return;
        }
        if l.presentation != Presentation::Page
            || self.grid.page.w < 812.
            || self.grid.page.h < 400.
        {
            m.chips(
                GROUPS
                    .iter()
                    .enumerate()
                    .map(|(i, s)| (s.to_string(), entry(Op::Pick(i)), part == i))
                    .collect(),
                if self.grid.page.w < 540. { 2 } else { 3 },
            );
        }
        let branch = b.space(l.target.workspace);
        let title = branch.map_or("已关闭", |w| w.name.as_str());
        let here = branch.is_some_and(|w| w.layout.is_some());
        m.section(GROUPS[part]);
        match part {
            0 => {
                m.toggle("启动时恢复普通标签", p.restore, Intent::Flip(Flag::Restore));
                m.label(if p.restore {
                    "仅还原可重放网址，保留原浏览环境"
                } else {
                    "普通临时标签不写入启动会话"
                });
            }
            1 => {
                m.explain(
                    format!(
                        "当前「{title}」  ·  {}  ·  {}  ·  {}",
                        if here {
                            "此工作区单独设置"
                        } else {
                            "跟随个人布局"
                        },
                        b.layout(l.target.workspace).name,
                        if b.look(l.target.workspace).style == Style::Lumen {
                            "炫"
                        } else {
                            "雅"
                        }
                    ),
                    Tone::Subtle,
                );
                m.toggle(
                    "显示独立搜索框",
                    b.layout(l.target.workspace).independent,
                    Intent::Flip(Flag::Independent),
                );
                m.toggle(
                    "显示书签栏",
                    b.layout(l.target.workspace).bar,
                    Intent::Flip(Flag::Bookmarks),
                )
            }
            2 => {
                m.toggle(
                    "双击关闭标签",
                    p.double_close,
                    Intent::Flip(Flag::DoubleClose),
                );
                m.toggle(
                    "再次点击活动标签返回上一页",
                    p.previous_click,
                    Intent::Flip(Flag::Previous),
                );
                m.explain(
                    "单击返回与双击关闭共用目标。启用一项会停用另一项。",
                    Tone::Subtle,
                );
            }
            3 => {
                if let Some(env) = b.env(l.target.environment) {
                    m.button(
                        "◇",
                        &env.name,
                        env.label(),
                        Intent::Show(Sheet::Route(env.id)),
                    )
                }
                m.explain("站点规则、出口检查与断线保护都在当前环境中核对。下载工具可选择目录或外部下载器。",Tone::Subtle);
            }
            4 => m.explain(
                "模型、上下文、模板和本地记忆在 AI 助手管理。浏览器按页面单独核对 Agent 操作。",
                Tone::Subtle,
            ),
            5 => {
                m.explain(
                    "站点权限与历史排除按身份生效。清理前会列出影响范围。",
                    Tone::Subtle,
                );
                m.toggle(
                    "内存压力下休眠空闲页",
                    p.pressure_sleep,
                    Intent::Flip(Flag::Pressure),
                )
            }
            _ => m.label(format!("{}   ·   {}", crate::PRODUCT, crate::VERSION)),
        }
        for (section, name, _, action) in settings_entries().into_iter().filter(|r| r.0 == part) {
            let value = match name {
                "本地统计" => if p.local_stats {
                    "本机汇总"
                } else {
                    "关闭"
                }
                .to_owned(),
                "搜索与地址栏" => b.engine(l.target.workspace).1.to_owned(),
                "工作区与身份" => format!("{} 个", b.workspaces.len()),
                _ => String::new(),
            };
            let _ = section;
            m.button("›", name, value, action)
        }
        for &t in tools(part) {
            if !matches!(t, Tool::Quick | Tool::Home | Tool::Import) {
                m.tool(t)
            }
        }
        if part == 0 {
            m.line();
            m.keys([
                ("炫与雅", Intent::Tool(Tool::Style), false),
                ("外观", Intent::Tool(Tool::Theme), false),
                ("布局", Intent::Tool(Tool::Layout), false),
            ])
        }
    }
    pub fn system_setup(&self, c: &Core, l: &Layer, m: &mut Panel, cx: &Cx, v: View) {
        let b = &c.b;
        let p = &b.prefs;
        match v {
            View::Files => {
                m.section("主页按钮");
                if let Some(url) = &p.start {
                    m.label(format!("当前   {}", navigation::host(url)))
                } else {
                    m.label("当前   智浏览器新标签页")
                }
                m.input(Field::Start);
                let address = self.text(Field::Start, cx);
                if !address.trim().is_empty() && navigation::checked_web(address.trim()).is_err() {
                    m.status("请输入完整的 HTTP 或 HTTPS 网址", Tone::Warn)
                }
                m.keys([
                    ("恢复内置主页", entry(Op::HomeReset), false),
                    (
                        "保存网址",
                        Intent::Directory(crate::directory::Op::Start),
                        true,
                    ),
                ]);
                m.label("Ctrl + T 和红色加号仍打开个人新标签页");
                m.toggle(
                    "导航链接默认在新标签打开",
                    p.quick_new,
                    Intent::Directory(crate::directory::Op::Choose(!p.quick_new)),
                );
                m.toggle(
                    "网页在新标签打开的链接放到后台",
                    p.background,
                    Intent::Flip(Flag::Background),
                );
                self.life_settings(c, m);
                m.section("外部链接");
                m.toggle(
                    "使用小智窗口临时打开",
                    p.hands.external_little,
                    Intent::SpaceOp(crate::spaces::Op::Toggle(12)),
                );
                m.explain("优先使用已设置的外部路由。有多个普通工作区且没有命中规则时，打开前选择目标身份。",Tone::Subtle);
                m.button(
                    "◇",
                    "设置外部链接规则",
                    "",
                    at(Sheet::Route(l.target.environment)),
                );
                m.section("本地文档");
                m.key(
                    "只读预览 HTML、MHTML、SVG…",
                    Intent::SpaceOp(crate::spaces::Op::Files),
                );
                button(m, "⊞", "Windows 默认应用", "", View::System)
            }
            View::System => {
                m.explain(
                    "完整安装版向 Windows 登记网页和本地文件的可选打开方式。默认项由系统保管。",
                    Tone::Normal,
                );
                m.label("协议   HTTP、HTTPS、zhi");
                m.label("文档   HTML、HTM、MHTML、MHT、SVG");
                if cfg!(feature = "qa") {
                    m.status("隔离验收中不打开系统设置", Tone::Subtle)
                } else {
                    m.key("打开 Windows 默认应用", entry(Op::DefaultApps))
                }
                m.explain(
                    "运行目录版与隔离安装可能没有登记。使用系统选项不会把旧资料并入新版本。",
                    Tone::Subtle,
                )
            }
            View::Context => {
                m.explain("网页菜单根据链接、选区与身份显示下列操作。网页自身的编辑和复制等系统项保持可用。",Tone::Subtle);
                for (i, &value) in p.context_menu.iter().enumerate() {
                    let index = (value & 127) as usize;
                    m.toggle(ENTRIES[index], value < 128, entry(Op::Context(i as u8, 0)));
                    m.keys([
                        ("上移", entry(Op::Context(i as u8, -1)), false),
                        ("下移", entry(Op::Context(i as u8, 1)), false),
                    ])
                }
                m.line();
                m.key("恢复网页菜单默认顺序和可见项", entry(Op::Context(255, 0)));
                m.button("⌘", "自定义超级菜单", "", show(View::Commands))
            }
            _ => {}
        }
    }
    pub fn context_edit(&mut self, c: &mut Core, index: u8, amount: i8) -> Fallible {
        if self.context_tab(&c.b).is_none_or(|t| c.b.private(t.id)) {
            return Err("请在普通窗口调整网页菜单".into());
        }
        let before = c.b.prefs.context_menu.clone();
        c.configure(
            self.id,
            Receipt {
                label: "已更新网页右键菜单",
                ..Default::default()
            },
            move |b| {
                let value = &mut b.prefs.context_menu;
                if *value != before {
                    return Err("原顺序已变化".into());
                }
                if index == 255 {
                    *value = DEFAULT_MENU.to_vec();
                    return Ok(());
                }
                let i = index as usize;
                if i >= value.len() {
                    return Err("原项目已变化".into());
                }
                let dst = i
                    .saturating_add_signed(amount as isize)
                    .min(value.len() - 1);
                if amount == 0 {
                    value[i] ^= 128
                } else {
                    value.swap(i, dst)
                }
                Ok(())
            },
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn actions_are_fixed_and_menu_order_is_explicit() {
        let mut a = DEFAULT_MENU.to_vec();
        assert!(valid_menu(&a));
        let start = code(&a);
        a[0] ^= 128;
        assert_ne!(start, code(&a));
        a[0] ^= 128;
        a.swap(0, 3);
        assert_ne!(start, code(&a));
        a[0] = a[1];
        assert!(!valid_menu(&a));
        assert!(!valid_menu(&[255; 10]))
    }
}
