use super::*;
use windows_sys::Win32::{
    Foundation::{POINT, RECT},
    Graphics::Gdi::*,
    UI::WindowsAndMessaging::*,
};

fn marker(form: WindowForm) -> u8 {
    match form {
        WindowForm::Main => 0,
        WindowForm::Little(_) => 1,
        WindowForm::Search => 2,
        WindowForm::Panel => 3,
        WindowForm::Pin => 4,
    }
}
fn owned(hwnd: isize) -> bool {
    let mut pid = 0;
    // SAFETY: the OS checks the HWND; no foreign process is opened.
    unsafe { GetWindowThreadProcessId(hwnd as _, &mut pid) != 0 && pid == std::process::id() }
}
pub fn toggle_maximize(w: &Window) -> Fallible {
    // GPUI 0.3's Windows zoom() always requests SW_MAXIMIZE. On the way
    // back let Windows restore the previous placement, including DPI and
    // monitor, without activating a background window or reentering GPUI.
    if !w.is_maximized() {
        w.zoom_window();
        return Ok(());
    }
    let h = hwnd(w);
    // SAFETY: only post the restore request to this GPUI window's own HWND.
    if !owned(h) || unsafe { ShowWindowAsync(h as _, SW_SHOWNOACTIVATE) } == 0 {
        return Err("无法还原窗口".into());
    }
    Ok(())
}
pub fn top(window: &Window, active: bool) -> Fallible {
    let h = hwnd(window);
    if !owned(h) {
        return Err("此窗口已关闭".into());
    }
    // SAFETY: this is the explicitly selected GPUI window, never the foreground app.
    let ok = unsafe {
        SetWindowPos(
            h as _,
            if active { HWND_TOPMOST } else { HWND_NOTOPMOST },
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
    };
    if ok == 0 {
        Err("无法更改当前窗口置顶状态".into())
    } else {
        Ok(())
    }
}
fn placement(
    area: RECT,
    width: i32,
    height: i32,
    saved: Option<(i32, i32, i32, i32)>,
) -> (i32, i32, i32, i32) {
    let aw = (area.right - area.left).max(1);
    let ah = (area.bottom - area.top).max(1);
    let width = saved.map_or(width, |v| v.2).clamp(1, aw);
    let height = saved.map_or(height, |v| v.3).clamp(1, ah);
    let left = saved
        .map_or(area.left + (aw - width) / 2, |v| v.0)
        .clamp(area.left, area.right - width);
    let top = saved
        .map_or(area.top + (ah - height) / 2, |v| v.1)
        .clamp(area.top, area.bottom - height);
    (left, top, width, height)
}
pub fn init_window(c: &mut Core, id: Id, w: &mut Window) {
    let h = hwnd(w);
    if !owned(h) {
        return;
    }
    c.hosts.handles.insert(id, h);
    let form = c.hosts.form(id);
    let tag = marker(form);
    if form.main() && id == 1 {
        return;
    }
    let mut point = POINT::default();
    let mut monitor = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let mut rect = RECT::default();
    // SAFETY: only queries the work area containing the invoking pointer.
    // The window movement is restricted to a newly created, owned HWND.
    unsafe {
        if GetCursorPos(&mut point) == 0 || GetWindowRect(h as _, &mut rect) == 0 {
            return;
        }
        let m = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
        if m.is_null() || GetMonitorInfoW(m, &mut monitor) == 0 {
            return;
        }
        let a = monitor.rcWork;
        let stored = c
            .hosts
            .remembered
            .get(&tag)
            .copied()
            .filter(|&(x, y, w, h)| {
                x + w / 2 >= a.left
                    && x + w / 2 < a.right
                    && y + h / 2 >= a.top
                    && y + h / 2 < a.bottom
            });
        let (left, top, width, height) =
            placement(a, rect.right - rect.left, rect.bottom - rect.top, stored);
        SetWindowPos(
            h as _,
            std::ptr::null_mut(),
            left,
            top,
            width,
            height,
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
    }
}
pub fn save_placement(c: &mut Core, id: Id, w: &Window) {
    let h = hwnd(w);
    if !owned(h) || w.is_fullscreen() || w.is_maximized() {
        return;
    }
    let mut r = RECT::default();
    // SAFETY: 'r' is a writable stack RECT for our own window.
    if unsafe { IsIconic(h as _) != 0 || GetWindowRect(h as _, &mut r) == 0 } {
        return;
    }
    if r.right - r.left > 220 && r.bottom - r.top > 140 {
        c.hosts.remembered.insert(
            marker(c.hosts.form(id)),
            (r.left, r.top, r.right - r.left, r.bottom - r.top),
        );
    }
}
fn tile(c: &Core, window: &Window) -> Fallible {
    let windows = c
        .main_windows()
        .filter_map(|id| c.hosts.handles.get(&id).copied().map(|v| (id, v)))
        .filter(|&(_, h)| owned(h))
        .collect::<std::collections::BTreeMap<_, _>>();
    if windows.len() < 2 {
        return Err("先打开第二个工作区窗口".into());
    }
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: user invoked tiling; only move this browser's registered main windows.
    unsafe {
        let m = MonitorFromWindow(hwnd(window) as _, MONITOR_DEFAULTTONEAREST);
        if m.is_null() || GetMonitorInfoW(m, &mut info) == 0 {
            return Err("找不到当前显示器".into());
        }
        let a = info.rcWork;
        let n = windows.len() as i32;
        let cols = if n <= 4 {
            2
        } else {
            (n as f32).sqrt().ceil() as i32
        };
        let rows = (n + cols - 1) / cols;
        let width = (a.right - a.left) / cols;
        let height = (a.bottom - a.top) / rows;
        if (width as f32) < 504. * window.scale_factor()
            || (height as f32) < 378. * window.scale_factor()
        {
            return Err("当前屏幕不足以并排显示这些窗口".into());
        }
        for (i, &h) in windows.values().enumerate() {
            if IsZoomed(h as _) != 0 || IsIconic(h as _) != 0 {
                ShowWindowAsync(h as _, SW_SHOWNOACTIVATE);
            }
            let i = i as i32;
            if SetWindowPos(
                h as _,
                std::ptr::null_mut(),
                a.left + i % cols * width,
                a.top + i / cols * height,
                width,
                height,
                SWP_NOACTIVATE | SWP_NOZORDER,
            ) == 0
            {
                return Err("部分窗口未能移动".into());
            }
        }
    }
    Ok(())
}
impl Shell {
    pub fn little_window(&mut self, c: &mut Core, mut l: Lens, cx: &mut Cx) -> Fallible {
        let ws =
            c.b.tab(l.tab)
                .filter(|t| t.transient == Some(self.id))
                .ok_or("查阅页已移动")?
                .workspace;
        if c.hosts
            .forms
            .values()
            .filter(|v| matches!(v, WindowForm::Little(_)))
            .count()
            >= 8
        {
            return Err("请先处理已经打开的小窗，现有页面均保留".into());
        }
        l.way = Way::Little;
        l.dock = None;
        l.active = true;
        let form = WindowForm::Little(l);
        let win = c.reserve_window(form, self.id);
        c.b.tab_mut(l.tab).unwrap().transient = Some(win);
        c.grant_end(l.tab);
        c.changed();
        let shared = self.shared.clone();
        cx.defer(move |cx| crate::shell::open(shared, win, ws, false, cx));
        Ok(())
    }
    pub fn window_action(
        &mut self,
        c: &mut Core,
        a: Op,
        r: Rect,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        match a {
            Op::BlankLittle => {
                let origin = self.context_tab(&c.b).ok_or("原页面已关闭")?.target();
                let ready = c.hosts.forms.iter().find_map(|(&win, form)| {
                    let WindowForm::Little(lens) = form else {
                        return None;
                    };
                    let t = c.b.tab(lens.tab)?;
                    (t.url == HOME
                        && t.transient == Some(win)
                        && t.workspace == origin.workspace
                        && t.environment == origin.environment
                        && (win == self.id || c.hosts.landing.get(&win) == Some(&self.id)))
                    .then_some(win)
                });
                if let Some(win) = ready {
                    c.notify(win, Notice::RecallLittle)
                } else {
                    let tab =
                        c.b.open(origin.workspace, HOME, Some(origin.tab), false, false)?;
                    c.b.tab_mut(tab).unwrap().transient = Some(self.id);
                    let l = Lens::new(tab, origin, Way::Little, r);
                    if let Err(e) = self.little_window(c, l, cx) {
                        let _ = c.b.close(tab, false);
                        return Err(e);
                    }
                    c.changed();
                }
                self.stack.clear();
                self.keyboard = None;
            }
            Op::Top => {
                let enable = !c.hosts.top.contains(&self.id);
                windows::top(w, enable)?;
                if enable {
                    c.hosts.top.insert(self.id);
                } else {
                    c.hosts.top.remove(&self.id);
                }
                self.say(if enable {
                    "窗口已置顶"
                } else {
                    "已取消置顶"
                });
                c.repaint()
            }
            Op::Merge(other) => {
                if self.confirm_notes(c, key(a.clone()), w, cx) {
                    return Ok(());
                }
                if self.id == other
                    || !self.surfaces.form.main()
                    || !c.main_windows().any(|v| v == other)
                {
                    return Err("合并目标已经变化".into());
                }
                if self.surfaces.lens.is_some() || self.surfaces.hidden.is_some() {
                    return Err("请先将查阅页转为标签".into());
                }
                c.hosts.landing.insert(self.id, other);
                self.stack.clear();
                return self.request_exit(c, w, cx);
            }
            Op::Tile => {
                tile(c, w)?;
                self.stack.clear()
            }
            Op::Desktop | Op::DesktopInput => {
                return self.desktop_open(c, a == Op::DesktopInput, w, cx);
            }
            _ => return Err("窗口操作已过期".into()),
        }
        Ok(())
    }
    pub fn window_panel(&self, c: &Core, l: &Layer, m: &mut Panel, t: Tool) {
        let b = &c.b;
        let Some(origin) = b.tab(l.target.tab) else {
            m.status("原页面已关闭", Tone::Warn);
            return;
        };
        let env = b.env(l.target.environment).unwrap();
        let in_lens = self.lens_focus(origin.id);
        let mini = self.surfaces.little();
        m.badge = env.name.clone();
        if in_lens {
            m.section(origin.display());
            m.keys([
                ("转为标签", key(Op::Promote), true),
                ("关闭查阅", key(Op::Close), false),
            ]);
            if !mini {
                m.keys([
                    ("并排核对", key(Op::Compare), false),
                    ("转小窗", key(Op::Little), false),
                    ("侧栏", key(Op::ConvertWeb), false),
                ]);
            }
            m.keys([
                ("阅读", key(Op::Tool(Tool::Read)), false),
                ("翻译", key(Op::Tool(Tool::Translate)), false),
                ("笔记", key(Op::Tool(Tool::Note)), false),
                ("AI", key(Op::Tool(Tool::Ai)), false),
            ]);
            m.keys([
                ("缩小", Intent::Pick(Pick::Zoom(-10)), false),
                ("原始", Intent::Pick(Pick::Zoom(0)), false),
                ("放大", Intent::Pick(Pick::Zoom(10)), false),
            ]);
            m.button(
                "◇",
                "此页身份与线路",
                env.label(),
                Intent::Show(Sheet::Route(env.id)),
            );
            if !b.private(origin.id) {
                m.section("在目标身份另开公开链接");
                for to in b.workspaces.iter().filter(|v| {
                    v.id != origin.workspace && b.env(v.environment).is_some_and(|e| !e.private)
                }) {
                    m.button(
                        &to.icon,
                        &to.name,
                        &b.env(to.environment).unwrap().name,
                        key(Op::Send(to.id)),
                    )
                }
            }
            return;
        }
        if let Some(item) = self.surfaces.hidden.and_then(|v| b.tab(v.tab)) {
            m.button(
                "▤",
                "恢复已收起的网页面板",
                item.display(),
                key(Op::SideRestore),
            )
        }
        if t == Tool::Windows {
            m.button(
                "Z",
                "打开空白小窗",
                b.prefs.shortcuts.value("space:little"),
                key(Op::BlankLittle),
            )
        }
        m.input(Field::Lookup);
        if t == Tool::WebPanel {
            m.action("在此处查阅", open_way(Way::Web));
            if !origin.internal() {
                m.key("用当前地址另开网页面板", key(Op::OpenCopy(Way::Web)))
            }
            m.explain(
                "面板初次在按钮旁展开，可以固定在左侧或右侧。转为标签时保留正在编辑的内容。",
                Tone::Subtle,
            );
            for (index, v) in b.prefs.sites.iter().enumerate() {
                m.button(
                    "◇",
                    &v.name,
                    navigation::host(&v.url),
                    key(Op::SideEntry(index)),
                );
                m.key("移除此快捷入口", key(Op::DeleteSide(index)))
            }
        } else {
            m.keys([
                ("预览", open_way(Way::Peek), true),
                ("小窗", open_way(Way::Little), false),
                ("网页面板", open_way(Way::Web), false),
                ("标签", open_way(Way::Tab), false),
            ]);
            m.primary = Some(open_way(Way::Peek));
            if !origin.internal() {
                m.keys([
                    ("预览此网址", key(Op::OpenCopy(Way::Peek)), false),
                    ("另开小窗", key(Op::OpenCopy(Way::Little)), false),
                ])
            }
            m.explain("Alt 点击网页链接可临时查阅，Esc 返回，Ctrl + Shift + Enter 转为标签，Ctrl + \\ 并排核对。",Tone::Subtle);
            m.button("⌕", "桌面搜索", "先搜本机", key(Op::Desktop));
            m.button(
                "⌕",
                "带入主动选中的文字",
                "不取旧剪贴板",
                key(Op::DesktopInput),
            );
            m.section("当前窗口");
            m.toggle("保持置顶", c.hosts.top.contains(&self.id), key(Op::Top));
            m.keys([
                ("新窗口", Intent::NewWindow, false),
                ("并排排列", key(Op::Tile), false),
            ]);
            let mut windows = c.main_windows().collect::<Vec<_>>();
            windows.sort_unstable();
            for id in windows.into_iter().filter(|&v| v != self.id) {
                let name =
                    c.b.workspaces
                        .iter()
                        .filter(|v| v.window == id)
                        .map(|v| v.name.as_str())
                        .collect::<Vec<_>>()
                        .join("、");
                m.button("↲", format!("合并到窗口 {id}"), name, key(Op::Merge(id)));
            }
            m.toggle(
                "外部链接用小窗打开",
                b.prefs.hands.external_little,
                key(Op::Toggle(12)),
            );
            m.toggle(
                "关闭小窗时保留可重放网址",
                b.prefs.hands.archive_mini,
                key(Op::Toggle(6)),
            );
            m.button("⌘", "鼠标与键盘", "手势偏好", key(Op::Preferences))
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn negative_monitor_coordinates_and_unplug() {
        let a = RECT {
            left: -1920,
            top: -82,
            right: 0,
            bottom: 998,
        };
        assert_eq!(
            placement(a, 720, 646, Some((3930, 2811, 720, 646))),
            (-720, 352, 720, 646)
        );
        assert_eq!(
            placement(a, 720, 646, Some((-8000, -9000, 6000, 4600))),
            (-1920, -82, 1920, 1080)
        );
    }
}
