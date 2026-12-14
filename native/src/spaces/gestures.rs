//! A release resolves one gesture on one document. There is no global mouse hook.
use super::*;
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum Gesture {
    #[default]
    Nothing,
    Back,
    Forward,
    Reload,
    New,
    Close,
    Reopen,
    Next,
    Previous,
    Address,
    Search,
    Note,
    Split,
    Read,
    Translate,
    ZoomIn,
    ZoomOut,
    Copy,
    Top,
    ScrollTop,
    ScrollBottom,
    Stop,
}
const OPTIONS: &[(Gesture, &str)] = &{
    use Gesture::*;
    [
        (Nothing, "不执行"),
        (Back, "后退"),
        (Forward, "前进"),
        (Reload, "刷新"),
        (New, "新标签"),
        (Close, "关闭标签"),
        (Reopen, "恢复关闭"),
        (Next, "后一页"),
        (Previous, "前一页"),
        (Address, "编辑地址"),
        (Search, "命令搜索"),
        (Note, "笔记"),
        (Split, "分屏"),
        (Read, "阅读"),
        (Translate, "翻译"),
        (ZoomIn, "放大"),
        (ZoomOut, "缩小"),
        (Copy, "复制链接"),
        (Top, "窗口置顶"),
        (ScrollTop, "回页首"),
        (ScrollBottom, "到页底"),
        (Stop, "停止加载"),
    ]
};
pub fn defaults() -> HashMap<String, Gesture> {
    use Gesture::*;
    [
        ("L", Back),
        ("R", Forward),
        ("D", New),
        ("U", ScrollTop),
        ("UD", Reload),
        ("DR", Close),
        ("LR", Reopen),
        ("DU", Stop),
        ("RD", ScrollBottom),
        ("DL", Note),
        ("UR", Split),
        ("wheel_up", Previous),
        ("wheel_down", Next),
        ("back", Back),
        ("forward", Forward),
    ]
    .into_iter()
    .map(|(a, b)| (a.into(), b))
    .collect()
}
fn icon(code: &str) -> String {
    match code {
        "wheel_up" => "按住右键向上滚动".into(),
        "wheel_down" => "按住右键向下滚动".into(),
        "blank" => "双击标签栏空白".into(),
        "back" => "鼠标后侧键".into(),
        "forward" => "鼠标前侧键".into(),
        _ => code
            .chars()
            .map(|v| match v {
                'L' => '←',
                'R' => '→',
                'U' => '↑',
                'D' => '↓',
                _ => '?',
            })
            .collect(),
    }
}
fn valid(code: &str) -> bool {
    matches!(
        code,
        "wheel_up" | "wheel_down" | "back" | "forward" | "blank"
    ) || (1..=4).contains(&code.len())
        && code.bytes().all(|v| b"LRUD".contains(&v))
        && !code.as_bytes().windows(2).any(|v| v[0] == v[1])
}
fn labeled(code: &str, h: &Interaction) -> &'static str {
    let op = h.right_drag.get(code).copied().unwrap_or_default();
    OPTIONS.iter().find(|e| e.0 == op).map_or("不执行", |v| v.1)
}
pub fn copy_text(t: &Tab, format: u8) -> String {
    let title = t.display().split_whitespace().collect::<Vec<_>>().join(" ");
    match format {
        1 => navigation::clean(&t.url),
        2 => format!("{}\n{}", title, t.url),
        3 => format!(
            "[{}](<{}>)",
            title
                .replace('\\', "\\\\")
                .replace('[', "\\[")
                .replace(']', "\\]"),
            t.url.replace('<', "%3C").replace('>', "%3E")
        ),
        _ => t.url.clone(),
    }
}
impl Shell {
    pub fn interactions_panel(&self, c: &Core, l: &Layer, m: &mut Panel) {
        let p = &c.b.prefs;
        let h = &p.hands;
        if l.what == Sheet::DragImage {
            if let Some((t, url)) = &self.surfaces.staged
                && *t == l.target
                && self.permits_target(c, *t)
            {
                m.status(navigation::host(url), Tone::Accent);
                m.explain(
                    "只把这张图片交给当前环境的下载工具。下一步可核对目录、文件名和线路。",
                    Tone::Subtle,
                );
                m.keys([
                    ("放弃", key(Op::CancelDrag), false),
                    ("检查下载", key(Op::DownloadImage), true),
                ])
            } else {
                m.status("原文档已变更，已取消", Tone::Warn);
                m.key("返回", Intent::Dismiss)
            }
            return;
        }
        if let Sheet::Stroke(code) = &l.what {
            m.section(icon(code));
            m.label("选择一次动作");
            m.chips(
                OPTIONS
                    .iter()
                    .map(|&(action, name)| {
                        (
                            name.into(),
                            key(Op::Gesture(code.clone(), action)),
                            action == h.right_drag.get(code).copied().unwrap_or_default(),
                        )
                    })
                    .collect(),
                3,
            );
            return;
        }
        m.button(
            "⌨",
            "快捷键与桌面搜索",
            "自定义",
            Intent::Show(Sheet::Keyboard),
        );
        let toggle = |n| key(Op::Toggle(n));
        m.section("标签栏");
        m.toggle(
            "双击关闭标签",
            p.double_close,
            Intent::Flip(Flag::DoubleClose),
        );
        m.toggle(
            "再点活动标签返回上一页",
            p.previous_click,
            Intent::Flip(Flag::Previous),
        );
        m.explain(
            "这两项共用点击区，启用其中一项时会关闭另一项。",
            Tone::Subtle,
        );
        m.toggle(
            "右键单击关闭，Shift + F10 打开菜单",
            h.right_close,
            toggle(1),
        );
        m.toggle("在标签上滚动切换", h.wheel_tabs, toggle(2));
        m.toggle("按住右键滚动切换标签", h.right_wheel, toggle(3));
        m.toggle("双击标签栏空白新建页面", h.double_empty, toggle(4));
        m.toggle("再次点击工作区返回上一区", h.prior_space, toggle(5));
        m.toggle("新标签放在来源旁边", h.new_adjacent, toggle(7));
        m.toggle("Ctrl + Tab 按最近使用顺序", h.old_order, toggle(8));
        m.toggle(
            "关闭最后一页时关闭窗口",
            p.close_last,
            Intent::Flip(Flag::CloseLast),
        );
        m.button(
            "↩",
            "关闭选中页后",
            ["回到之前的页面", "优先右侧", "优先左侧"][h.close_policy.min(2) as usize],
            toggle(9),
        );
        m.section("网页");
        m.toggle("Alt 点击链接临时查阅", h.alt_peek, toggle(0));
        m.toggle("右键轨迹、侧键与超级拖拽", h.gestures, toggle(10));
        m.explain("按住右键绘制轨迹，松开后执行一次。把选中文字、链接或图片放到网页底部的提示区，分别搜索、打开或进入保存预览。Esc 取消。",Tone::Subtle);
        if !self.surfaces.gesture_seen.is_empty() {
            m.status(
                format!("上次识别  ·  {}", icon(&self.surfaces.gesture_seen)),
                Tone::Accent,
            )
        }
        let mut codes = std::iter::once("blank".to_owned())
            .chain(defaults().into_keys())
            .chain(h.right_drag.keys().cloned())
            .collect::<Vec<_>>();
        codes.sort_by_key(|s| (s.len(), s.clone()));
        codes.dedup();
        for code in codes {
            m.button(
                "✧",
                icon(&code),
                labeled(&code, h),
                Intent::Show(Sheet::Stroke(code)),
            );
        }
        m.label("新增轨迹，如 LDR（左、下、右），最多四段");
        m.input(Field::Tag);
        m.key("分配动作", key(Op::TestGesture));
        m.key("恢复默认手势", toggle(11));
        m.section("打开和复制");
        m.keys([
            ("打开文件…", key(Op::Files), false),
            ("另存 PDF…", key(Op::Pdf), false),
        ]);
        m.keys([
            ("原网址", key(Op::Clipboard(0)), false),
            ("清理网址", key(Op::Clipboard(1)), false),
        ]);
        m.keys([
            ("带标题", key(Op::Clipboard(2)), false),
            ("Markdown", key(Op::Clipboard(3)), false),
        ]);
    }
    pub fn gesture_action(
        &mut self,
        c: &mut Core,
        a: Op,
        r: Rect,
        d: u8,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        match a {
            Op::Toggle(index) => {
                let h = &mut c.b.prefs.hands;
                match index {
                    0 => h.alt_peek = !h.alt_peek,
                    1 => h.right_close = !h.right_close,
                    2 => h.wheel_tabs = !h.wheel_tabs,
                    3 => h.right_wheel = !h.right_wheel,
                    4 => {
                        h.double_empty = !h.double_empty;
                        if h.double_empty
                            && h.right_drag
                                .get("blank")
                                .is_none_or(|v| *v == Gesture::Nothing)
                        {
                            h.right_drag.insert("blank".into(), Gesture::New);
                        }
                    }
                    5 => h.prior_space = !h.prior_space,
                    6 => h.archive_mini = !h.archive_mini,
                    7 => h.new_adjacent = !h.new_adjacent,
                    8 => h.old_order = !h.old_order,
                    9 => h.close_policy = (h.close_policy.min(2) + 1) % 3,
                    10 => h.gestures = !h.gestures,
                    11 => {
                        h.right_drag = defaults();
                        h.double_empty = false
                    }
                    12 => h.external_little = !h.external_little,
                    _ => return Err("手势选项已失效".into()),
                }
                c.changed()
            }
            Op::Gesture(code, op) => {
                let map = &mut c.b.prefs.hands.right_drag;
                if !valid(&code) || !map.contains_key(&code) && map.len() >= 72 {
                    return Err("手势应为 1 至 4 段，最多保存 72 个".into());
                }
                let blank = code == "blank";
                map.insert(code, op);
                if blank {
                    c.b.prefs.hands.double_empty = op != Gesture::Nothing
                }
                self.stack.pop();
                c.changed()
            }
            Op::TestGesture => {
                let code = self.text(Field::Tag, cx).trim().to_ascii_uppercase();
                if !valid(&code) {
                    return Err("按方向用 L、R、U、D，连续同向只需一段".into());
                }
                return self.show(c, Sheet::Stroke(code), key(a), r, d, w, cx);
            }
            Op::Preferences => return self.show(c, Sheet::Interactions, key(a), r, d, w, cx),
            Op::Clipboard(format) => {
                let t = if d > 0 && self.pop().is_some() {
                    c.b.resolve(self.pop().unwrap().target)?
                } else {
                    self.context_tab(&c.b).ok_or("页面已关闭")?
                };
                cx.write_to_clipboard(g::ClipboardItem::new_string(copy_text(t, format)));
                self.stack.clear();
                self.say("链接已复制")
            }
            Op::DownloadImage => {
                let (target, url) = self.surfaces.staged.clone().ok_or("拖动已取消")?;
                if !self.permits_target(c, target)
                    || self
                        .pop()
                        .is_none_or(|l| l.target != target || l.what != Sheet::DragImage)
                {
                    return Err("来源已变化，未开始下载".into());
                }
                self.transfer_drag_image(c, target, &url, w, cx)?;
                self.surfaces.staged = None
            }
            Op::CancelDrag => {
                self.surfaces.staged = None;
                self.stack.pop();
                self.for_shell(w, cx)
            }
            _ => return Err("找不到原操作".into()),
        }
        Ok(())
    }
    pub fn handle_gesture(
        &mut self,
        c: &mut Core,
        event: &Event,
        target: Target,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        if !c.b.prefs.hands.gestures
            || !self.permits_target(c, target)
            || event.doc != target.document
            || !self.surfaces.positions.contains_key(&target.tab)
        {
            return Ok(());
        }
        self.focus_origin(c, target.tab)?;
        let v = &event.data;
        let area = self.surfaces.positions[&target.tab];
        let a = rect(
            area.x + (number(&v["x"]) as f32).min(area.w),
            area.y + (number(&v["y"]) as f32).min(area.h),
            2.,
            2.,
        );
        if event.kind == "super_drag" {
            let kind = string(&v["kind"]);
            let url = if kind == "text" {
                let input = string(&v["text"]);
                let text = input.trim();
                if text.is_empty() || text.chars().count() > 1024 {
                    return Err("请选择不超过 1,024 字的内容".into());
                }
                navigation::search(c.b.engine(self.ws).2, text)?
            } else {
                navigation::checked_web(&string(&v["url"]))?
            };
            return match kind.as_str() {
                "text" | "link" => self.begin_reading(c, target, &url, Way::Tab, a, w, cx),
                "image" => {
                    self.surfaces.staged = Some((target, url));
                    self.show(c, Sheet::DragImage, Intent::None, a, 0, w, cx)
                }
                _ => Ok(()),
            };
        }
        let code = string(&v["code"]);
        if !valid(&code) || code.starts_with("wheel") && !c.b.prefs.hands.right_wheel {
            return Ok(());
        }
        self.surfaces.gesture_seen = code.clone();

        let op =
            c.b.prefs
                .hands
                .right_drag
                .get(&code)
                .copied()
                .unwrap_or_default();
        self.perform_gesture(c, target, a, op, w, cx)
    }
    pub fn perform_gesture(
        &mut self,
        c: &mut Core,
        target: Target,
        a: Rect,
        op: Gesture,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        use Gesture::*;
        if self.lens_focus(target.tab) && matches!(op, New | Reopen | Next | Previous) {
            return Err("先将临时页转为标签，再切换或新建".into());
        }
        let act = match op {
            Nothing => {
                self.say("尚未分配动作");
                return Ok(());
            }
            Stop => return c.act(target.tab, Action::Stop),
            ScrollTop | ScrollBottom => {
                c.page(
                    self.id,
                    target,
                    zhi_engine::PageAction::Locate {
                        text: String::new(),
                        scroll: if op == ScrollTop { 0 } else { 16_777_215 },
                    },
                    crate::runtime::Purpose::ResumeScroll,
                    0,
                )?;
                return Ok(());
            }
            Back => Intent::Tool(Tool::Back),
            Forward => Intent::Tool(Tool::Forward),
            Reload => Intent::Tool(Tool::Reload),
            New => Intent::NewTab,
            Close => Intent::Close(target.tab),
            Reopen => Intent::Reopen(0),
            Next | Previous => self.cycle_tabs(c, target.tab, op == Previous, false),
            Address => Intent::Focus(if self.lens_focus(target.tab) {
                Field::Lens
            } else {
                Field::Address
            }),
            Search => Intent::Tool(Tool::Command),
            Note => Intent::Tool(Tool::Note),
            Split => Intent::Tool(Tool::Split),
            Read => Intent::Tool(Tool::Read),
            Translate => Intent::Tool(Tool::Translate),
            ZoomIn => Intent::Pick(Pick::Zoom(10)),
            ZoomOut => Intent::Pick(Pick::Zoom(-10)),
            Copy => key(Op::Clipboard(0)),
            Top => key(Op::Top),
        };
        self.mods = g::Modifiers::default();
        self.execute(c, act, a, 0, w, cx)
    }
}
impl Interaction {
    pub fn import(&mut self, raw: &serde_json::Value) -> Vec<String> {
        use Gesture::*;
        let Some(items) = raw.as_object() else {
            return Vec::new();
        };
        let mut report = vec![];
        let mut accepted = 0;
        for (key, action) in items.iter().take(72) {
            let code = match key.as_str() {
                "X1" => "back",
                "X2" => "forward",
                s => s,
            };
            let out = match action.as_str().unwrap_or_default() {
                "goBack" => Back,
                "goForward" => Forward,
                "newTab" => New,
                "closeTab" => Close,
                "refresh" => Reload,
                "stopLoad" => Stop,
                "scrollTop" => ScrollTop,
                "scrollBottom" => ScrollBottom,
                "reopenTab" => Reopen,
                "none" => Nothing,
                _ => {
                    report.push("有一项手势动作不可迁移，保留现有分配".into());
                    continue;
                }
            };
            if !valid(code) {
                report.push("已跳过格式异常的手势轨迹".into());
                continue;
            }
            if code == "blank" {
                self.double_empty = out != Nothing
            }
            self.right_drag.insert(code.to_owned(), out);
            accepted += 1;
        }
        if accepted > 0 {
            report.insert(
                0,
                format!("保留 {accepted} 个 4.0 手势分配，网页手势仍按原开关执行"),
            )
        }
        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_resolution_per_stroke() {
        let keys = defaults();
        assert!(keys.keys().all(|k| valid(k)));
        assert!(
            valid("DRUL") && !valid("LDD") && !valid("DDRR") && !valid("右") && !valid("LURDR")
        );
        let t = Tab::new(
            9,
            1,
            1,
            "https://example.org/hello?a=3&utm_medium=qa#x".into(),
        );
        assert_eq!(copy_text(&t, 1), "https://example.org/hello?a=3#x");
        assert_eq!(copy_text(&t, 0), t.url);
        assert!(copy_text(&t, 3).ends_with("#x>)"));
    }
}
