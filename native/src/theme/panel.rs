use super::*;
use Op as A;
use Section as S;
fn slot(layout: &Layout, tool: Tool) -> &'static str {
    if layout.hidden.contains(&tool) {
        "隐藏"
    } else if layout.left.contains(&tool) {
        if layout.pinned.contains(&tool) {
            "左侧 · 固定"
        } else {
            "左侧"
        }
    } else if layout.right.contains(&tool) {
        if layout.pinned.contains(&tool) {
            "右侧 · 固定"
        } else {
            "右侧"
        }
    } else if layout.title.contains(&tool) {
        "顶栏"
    } else {
        "更多"
    }
}
fn sizes(m: &mut Panel, k: Knob, name: &str, value: u16, delta: i16) {
    let text = if value == 0 {
        "自动".into()
    } else {
        format!("{value} DIP")
    };
    m.label(format!("{name}    {text}"));
    let less = entry(A::Dim(k, -delta));
    let more = entry(A::Dim(k, delta));
    if k == Knob::Address {
        m.keys([
            ("缩短", less, false),
            ("自动", entry(A::Dim(k, 0)), value == 0),
            ("加长", more, false),
        ])
    } else {
        m.keys([("−  减小", less, false), ("＋  增大", more, false)])
    }
}
fn face(m: &mut Panel, name: &str, n: u8, names: &[&str], selected: usize) {
    m.section(name);
    m.chips(
        names
            .iter()
            .enumerate()
            .map(|(i, v)| {
                (
                    v.to_string(),
                    if n == 0 {
                        Intent::Pick(Pick::Font(i))
                    } else {
                        entry(A::Face(n, i))
                    },
                    selected == i,
                )
            })
            .collect(),
        2,
    );
}
fn location(m: &mut Panel, d: &Edit) {
    if !matches!(
        d.goal,
        Goal::Switch(_) | Goal::Follow | Goal::Copy(_) | Goal::Remove(_)
    ) {
        m.keys([
            (
                "个人布局",
                entry(A::Destination(Destination::Personal)),
                d.goal == Goal::Personal,
            ),
            (
                "仅此工作区",
                entry(A::Destination(Destination::Workspace)),
                d.goal == Goal::Workspace,
            ),
        ]);
        if d.goal == Goal::Personal && d.base.local.is_some() {
            m.explain(
                "这里只更新个人布局。当前工作区已有单独的布局，恢复跟随后才会采用。",
                Tone::Warn,
            )
        }
    }
    if d.base.local.is_some() && d.goal != Goal::Follow {
        m.key("恢复跟随个人布局并预览", entry(A::Follow))
    }
    if let Goal::Switch(_) = d.goal {
        m.explain(
            "保存后切换个人布局，当前工作区将跟随该布局。其他工作区的独立设置会保留。",
            Tone::Subtle,
        )
    }
}
fn save(m: &mut Panel, d: &Edit, c: &Core) {
    if d.touched() {
        let text = format!("保存至{}", d.goal.title());
        m.keys([
            (&text, entry(A::Commit), true),
            ("取消预览", entry(A::Discard), false),
        ]);
        m.primary.get_or_insert_with(|| entry(A::Commit));
        let mut buttons = vec![];
        if !d.past.is_empty() {
            buttons.push(("上一步".to_string(), entry(A::Previous), false))
        }
        if !d.future.is_empty() {
            buttons.push(("重做".to_string(), entry(A::Redo), false))
        }
        buttons.push((
            if d.preview { "看原来" } else { "看预览" }.to_owned(),
            entry(A::Preview),
            d.preview,
        ));
        buttons.push(("另存为".into(), go(S::New), false));
        m.chips(buttons, 4);
    } else if c.skin.last(d.base.ws).is_some() {
        m.key("撤销上一次保存", entry(A::Undo))
    }
}
impl Shell {
    pub fn design_panel(&self, c: &Core, l: &Layer, m: &mut Panel, cx: &Cx) {
        let Some(d) = self.workshop.draft.as_ref() else {
            m.status("预览已收起，请重新打开", Tone::Warn);
            return;
        };
        let p = &d.trial.look;
        let layout = &d.trial.layout;
        let current = if d.base.local.is_some() {
            "工作区专用"
        } else {
            "个人布局"
        };
        let name = &d.base.layout().name;
        m.badge = if d.touched() {
            if d.preview {
                "仅预览"
            } else {
                "对照原样"
            }
        } else {
            current
        }
        .into();
        if self.workshop.receipt.is_some() {
            m.status("正在保存，等待本机写入成功", Tone::Accent);
            return;
        }
        if self.workshop.job.is_some() {
            m.status("正在处理本机文件", Tone::Accent);
            m.key("取消等待", entry(A::CancelPending));
            return;
        }
        if !d.error.is_empty() {
            m.explain(&d.error, Tone::Warn);
            m.keys([
                ("取当前值", entry(A::Restore), false),
                ("保留副本", go(S::New), false),
            ])
        }
        if !d.label.is_empty() {
            m.explain(&d.label, Tone::Accent)
        }
        if let Some(key) = &p.wallpaper
            && let Some(msg) = c.skin.images.errors.get(key)
        {
            m.explain(
                format!("{msg}。当前显示内置背景，原配置未更改。"),
                Tone::Warn,
            );
            m.key("重新读取壁纸", entry(A::Reload))
        }
        if matches!(
            l.what,
            Sheet::Tool(Tool::Layout | Tool::Theme) | Sheet::MenuItem(_)
        ) {
            save(m, d, c);
        }
        match l.what {
            Sheet::Tool(Tool::Theme) => {
                m.label(format!("来源  ·  {current}「{name}」"));
                m.keys([
                    (
                        "炫   Lumen",
                        if p.style == Style::Lumen {
                            entry(A::Review)
                        } else {
                            entry(A::Style)
                        },
                        p.style == Style::Lumen,
                    ),
                    (
                        "雅   Elegant",
                        if p.style == Style::Elegant {
                            entry(A::Review)
                        } else {
                            entry(A::Style)
                        },
                        p.style == Style::Elegant,
                    ),
                ]);
                m.section(format!(
                    "底色  ·  {}   #{:06X}",
                    if p.base_rgb.is_some() {
                        "自定"
                    } else {
                        BASES[p.base].0
                    },
                    p.base()
                ));
                m.palette(
                    BASES
                        .iter()
                        .enumerate()
                        .map(|(i, &(name, rgb))| {
                            (
                                name.to_owned(),
                                solid(rgb),
                                Intent::Pick(Pick::Base(i)),
                                p.base_rgb.is_none() && p.base == i,
                            )
                        })
                        .collect(),
                );
                m.section(format!(
                    "强调色  ·  {}   #{:06X}",
                    if p.accent_rgb.is_some() {
                        "自定"
                    } else {
                        ACCENTS[p.accent].0
                    },
                    p.accent()
                ));
                m.palette(
                    ACCENTS
                        .iter()
                        .enumerate()
                        .map(|(i, &(name, rgb))| {
                            (
                                name.to_owned(),
                                solid(rgb),
                                Intent::Pick(Pick::Accent(i)),
                                p.accent_rgb.is_none() && p.accent == i,
                            )
                        })
                        .collect(),
                );
                m.keys([
                    ("自定色值", go(S::Color), false),
                    ("壁纸", go(S::Wallpaper), false),
                    ("字体", go(S::Fonts), false),
                    ("光影", go(S::Motion), false),
                ]);
                m.toggle("跟随系统明暗", p.system, Intent::Flip(Flag::System));
                m.toggle("手动深色外观", p.dark, Intent::Flip(Flag::Dark));
                m.toggle("高对比", p.contrast, Intent::Flip(Flag::Contrast));
                m.toggle("减少透明度", p.solid, Intent::Flip(Flag::Solid));
                m.toggle("减少动态", p.reduced, Intent::Flip(Flag::Reduced));
                if c.skin.images.system.high.is_some() {
                    m.status("系统高对比正在生效，个人配色仍保留", Tone::Accent)
                }
                if c.skin.images.system.reduce {
                    m.status("系统已减少动态，个人雪量仍保留", Tone::Accent)
                }
                m.line();
                location(m, d);
                m.keys([
                    ("布局与尺寸", Intent::Tool(Tool::Layout), false),
                    ("另存为布局", go(S::New), false),
                ]);
                m.key("Chrome 主题与扩展", Intent::Tool(Tool::Extensions));
                if d.touched() {
                    save(m, d, c)
                }
                m.section("高级");
                m.danger("恢复默认外观…", go(S::Erase));
            }
            Sheet::Tool(Tool::Layout) => {
                m.label(format!("来源  ·  {current}「{name}」"));
                m.section("试用个人布局");
                m.chips(
                    d.base
                        .personal
                        .iter()
                        .enumerate()
                        .map(|(i, v)| {
                            (
                                v.name.clone(),
                                Intent::Pick(Pick::Layout(i)),
                                matches!(d.goal,Goal::Switch(n)if n==i)
                                    || matches!(d.goal, Goal::Personal) && d.base.index == i,
                            )
                        })
                        .collect(),
                    3,
                );
                m.keys([
                    ("布局管理", go(S::Profile), false),
                    ("复制试用", go(S::New), false),
                ]);
                m.section("密度");
                m.chips(
                    ["紧凑", "日常", "宽松"]
                        .iter()
                        .enumerate()
                        .map(|(i, v)| {
                            (
                                v.to_string(),
                                Intent::Pick(Pick::Density(i)),
                                p.density == i,
                            )
                        })
                        .collect(),
                    3,
                );
                m.toggle("竖排标签", layout.vertical, Intent::Flip(Flag::Vertical));
                m.toggle(
                    "侧栏置右",
                    layout.sidebar == Side::Right,
                    Intent::Flip(Flag::RailSide),
                );
                m.toggle("书签栏", layout.bar, Intent::Flip(Flag::Bookmarks));
                m.toggle(
                    "独立搜索",
                    layout.independent,
                    Intent::Flip(Flag::Independent),
                );
                m.keys([
                    ("按键与停靠", go(S::Keys), true),
                    ("大小与位置", go(S::Shape), false),
                ]);
                if !self.chrome.overflow.is_empty() {
                    m.label(format!(
                        "窗口放宽后可恢复 {} 项，顺序不变",
                        self.chrome.overflow.len()
                    ))
                }
                location(m, d);
                m.keys([
                    ("导入预览", go(S::Import), false),
                    ("导出副本", entry(A::Export), false),
                ]);
                m.explain(
                    "布局文件只含显示和工具偏好，不带壁纸文件、账号、网络、任务或授权。",
                    Tone::Subtle,
                );
                if d.touched() {
                    save(m, d, c)
                }
            }
            Sheet::MenuItem(t) => {
                crate::center::pin_tool(m, &c.b.prefs, t);
                m.title = t.label().into();
                m.label(format!(
                    "当前来自{current}「{name}」   ·   {}",
                    slot(layout, t)
                ));
                if matches!(t, Tool::Menu | Tool::Back | Tool::More) {
                    m.explain("保留这个常驻入口，窄窗口也能找到菜单和后退。", Tone::Subtle);
                } else {
                    m.keys([
                        (
                            "固定在左边",
                            Intent::Customize(t, Some(Side::Left), true, false),
                            layout.pinned.contains(&t) && layout.left.contains(&t),
                        ),
                        (
                            "固定在右边",
                            Intent::Customize(t, Some(Side::Right), true, false),
                            layout.pinned.contains(&t) && layout.right.contains(&t),
                        ),
                    ]);
                    m.keys([
                        ("放在顶栏", entry(A::Top(t)), layout.title.contains(&t)),
                        (
                            "移到更多",
                            Intent::Customize(t, None, false, false),
                            slot(layout, t) == "更多",
                        ),
                        (
                            "隐藏",
                            Intent::Customize(t, None, false, true),
                            layout.hidden.contains(&t),
                        ),
                    ]);
                    if layout.title.contains(&t)
                        || layout.left.contains(&t)
                        || layout.right.contains(&t)
                    {
                        m.keys([
                            ("←  前移", entry(A::Order(t, -1)), false),
                            ("后移  →", entry(A::Order(t, 1)), false),
                        ])
                    }
                    if layout.left.contains(&t) || layout.right.contains(&t) {
                        m.toggle(
                            "窄窗优先显示",
                            layout.pinned.contains(&t),
                            entry(A::Priority(t)),
                        )
                    }
                    if self.chrome.overflow.contains(&t) && layout.pinned.contains(&t) {
                        m.status("已固定，窗口放宽后显示，仍在更多中", Tone::Accent)
                    }
                    m.explain(
                        "固定只改变按键位置和显示优先级。临时面板仍在触发处展开。",
                        Tone::Subtle,
                    );
                    location(m, d)
                }
                if let Some(side) = layout.docks.get(&t) {
                    m.button(
                        "↙",
                        "取消此工具的停靠偏好",
                        if *side == Side::Left {
                            "左侧"
                        } else {
                            "右侧"
                        },
                        entry(A::RemoveDock(t)),
                    )
                }
                m.tool(Tool::Layout);
            }
            Sheet::Decor(section) => match section {
                S::Color => {
                    m.label("底色  ·  六位十六进制 RGB");
                    m.input(Field::Theme(1));
                    m.label("强调色");
                    m.input(Field::Theme(2));
                    m.explain(
                        "按当前亮度自动校正文字、边框与取回按钮，保留原色值。",
                        Tone::Subtle,
                    );
                    m.action("预览色值", entry(A::SetColor));
                }
                S::Fonts => {
                    face(m, "界面与导航", 0, &FONTS, p.font);
                    face(m, "笔记编辑", 1, &FONTS, p.note_font);
                    face(m, "代码", 2, &CODE_FONTS, p.code_font);
                    face(m, "阅读", 3, &FONTS, p.reader_font);
                    m.label("缺少字形时由系统寻找可用字体")
                }
                S::Motion => {
                    m.section(format!("玻璃着色   {}%", p.glass));
                    m.keys([
                        ("更通透", Intent::Pick(Pick::Glass(-10)), false),
                        ("更凝实", Intent::Pick(Pick::Glass(10)), false),
                    ]);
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
                        ["关闭", "自动融化", "持续堆积"][p.banks as usize],
                        Intent::Flip(Flag::Banks),
                    );
                    m.toggle("减少动态", p.reduced, Intent::Flip(Flag::Reduced));
                    m.toggle("减少透明度", p.solid, Intent::Flip(Flag::Solid));
                    m.label("暂停保留雪景，关闭雪量可隐藏。点击首页圆 Z 清雪和专注");
                    m.label(self.frames.description())
                }
                S::Import | S::Wallpaper => {
                    let image = section == S::Wallpaper;
                    let id = Field::Theme(if image { 3 } else { 4 });
                    if image {
                        let photo = self
                            .workshop
                            .photo
                            .as_ref()
                            .filter(|v| Some(&v.stored.key) == p.wallpaper.as_ref())
                            .map(|v| v.image.clone())
                            .or_else(|| c.skin.images.lookup(p.wallpaper.as_deref()))
                            .unwrap_or_else(|| c.wallpaper.clone());
                        m.image(photo.photo.clone(), photo.aspect, 144.);
                        m.label("PNG、JPG、WebP   ·   最多 20 MiB 与 2400 万像素");
                        m.explain("保留原文件，只把去除元数据的显示副本保存到本机。恢复内置背景不会删除原图。",Tone::Subtle);
                    } else {
                        m.explain(
                            "选择本机布局文件。导入只会替换预览，保存后才会影响本机配置。",
                            Tone::Subtle,
                        )
                    }
                    m.input(id);
                    m.keys([
                        ("选择文件", entry(A::Browse(image)), false),
                        ("读取预览", entry(A::Load(image)), true),
                    ]);
                    m.primary = Some(entry(A::Load(image)));
                    if image {
                        m.key("恢复内置背景", entry(A::Background))
                    }
                }
                S::Keys => {
                    m.input(Field::Theme(5));
                    let query = self.text(Field::Theme(5), cx).trim().to_lowercase();
                    for tool in prefs::all_tools().into_iter().filter(|k| {
                        format!("{} {k:?}", k.label())
                            .to_lowercase()
                            .contains(&query)
                    }) {
                        m.button(
                            tool.icon(),
                            tool.label(),
                            slot(layout, tool),
                            Intent::Show(Sheet::MenuItem(tool)),
                        )
                    }
                }
                S::Shape => {
                    m.section("工具栏可见性");
                    m.label(if layout.immersive {
                        "沉浸浏览"
                    } else if layout.hide_on_web {
                        "网页自动收起"
                    } else {
                        "始终显示"
                    });
                    m.toggle(
                        "网页自动收起，首页保留",
                        layout.hide_on_web,
                        Intent::Flip(Flag::HideOnWeb),
                    );
                    m.toggle(
                        "沉浸浏览，移到顶边可展开",
                        layout.immersive,
                        Intent::Flip(Flag::Immersive),
                    );
                    m.explain("两项均关闭时常显。移至顶边或竖排侧边可唤出，Ctrl + L 可直接定位地址栏。停靠和授权状态优先保留。",Tone::Subtle);
                    m.toggle("首页时钟与搜索靠左", layout.home_left, entry(A::HomeLeft));
                    sizes(m, Knob::Tabs, "横排标签上限", layout.tabs, 16);
                    sizes(m, Knob::Rail, "竖栏宽度", layout.rail, 16);
                    sizes(m, Knob::Bar, "书签栏高度", layout.bar_height, 2);
                    sizes(
                        m,
                        Knob::Address,
                        "地址栏宽度 · 与独立搜索共享",
                        layout.address,
                        32,
                    );
                    sizes(m, Knob::Panels, "停靠面板默认宽度", layout.dock_width, 24);
                    let mut own = layout.dock_widths.iter().collect::<Vec<_>>();
                    own.sort_by_key(|(k, _)| k.label());
                    for (&tool, &width) in own {
                        m.button(
                            tool.icon(),
                            format!("{}  ·  {width} DIP", tool.label()),
                            "清除独立停靠设置",
                            entry(A::RemoveDock(tool)),
                        )
                    }
                }
                S::Profile => {
                    m.label("编辑布局名称");
                    m.input(Field::Theme(0));
                    m.key("预览名称", entry(A::Rename));
                    m.keys([
                        ("另存副本", go(S::New), false),
                        ("使用全局配色", entry(A::DropLook), false),
                    ]);
                    m.section("个人布局");
                    for (i, v) in d.base.personal.iter().enumerate() {
                        if i == d.base.index {
                            m.status(format!("{}   ·   正在使用", v.name), Tone::Accent)
                        } else {
                            m.button("−", &v.name, "移除…", go(S::Remove(i)))
                        }
                    }
                }
                S::New => {
                    m.label("个人布局副本名称");
                    m.input(Field::Theme(6));
                    m.explain("保存并试用此副本，当前工作区将跟随新布局。保留原布局和其他工作区的独立设置。副本不带网页、账号、网络或权限。",Tone::Subtle);
                    m.action("保存并试用副本", entry(A::SaveAs));
                    return;
                }
                S::Remove(index) => {
                    let Some(layout) = d.base.personal.get(index) else {
                        return;
                    };
                    m.explain(
                        format!(
                            "仅移除「{}」的外观和布局副本。工作区、标签与账号不受影响。",
                            layout.name
                        ),
                        Tone::Warn,
                    );
                    m.key("取消", Intent::Dismiss);
                    m.danger("确认移除", entry(A::Delete(index)));
                    return;
                }
                S::Erase => {
                    m.explain("将当前预览恢复为炫的初始外观、字体、雪量和背景。保留导航与工具顺序，保存后才生效。",Tone::Warn);
                    m.key("取消", Intent::Dismiss);
                    m.danger("恢复并预览", entry(A::Reset));
                    return;
                }
            },
            _ => {}
        }
        if let Sheet::Decor(section) = l.what {
            if d.touched()
                && matches!(
                    section,
                    S::Motion | S::Fonts | S::Wallpaper | S::Color | S::Keys | S::Shape
                )
            {
                save(m, d, c)
            }
            m.key("返回上一级", Intent::Back)
        }
    }
}
