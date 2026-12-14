//! All previews use local coordinates. Cross-window drops only consult an
//! explicitly registered work-space button on a main window in this process.
use super::*;
use crate::spaces::tabs::GroupOp;
use windows_sys::Win32::{
    Foundation::POINT,
    Graphics::Gdi::{ClientToScreen, ScreenToClient},
    UI::WindowsAndMessaging::*,
};
#[derive(Clone, Debug)]
pub enum Preview {
    Ratio(Id, u16, u16),
    Dock(usize, u16, u16),
    Categories(Vec<crate::navigation::Category>),
    Tabs(Vec<Id>),
    Spaces(Vec<Id>),
}
#[derive(Default)]
pub struct DropList {
    pub workspaces: Vec<(Id, Rect)>,
    pub scale: f32,
}
impl DropList {
    pub fn update(plane: &Plane, scale: f32) -> Self {
        Self {
            scale,
            workspaces: plane
                .hits
                .iter()
                .filter_map(|h| {
                    if let Intent::Space(id) = h.action {
                        Some((id, h.r))
                    } else {
                        None
                    }
                })
                .collect(),
        }
    }
}
fn cross_space(c: &Core, w: &Window, self_id: Id, point: (f32, f32)) -> Option<Id> {
    let mut screen = POINT {
        x: (point.0 * w.scale_factor()).round() as i32,
        y: (point.1 * w.scale_factor()).round() as i32,
    };
    // SAFETY: GPUI supplies the sender. Only a handle in our main-window
    // registry is eligible, and we never send a message to another app.
    unsafe {
        if ClientToScreen(hwnd(w) as _, &mut screen) == 0 {
            return None;
        }
        let h = GetAncestor(WindowFromPoint(screen), GA_ROOT);
        let mut pid = 0;
        if h.is_null() || GetWindowThreadProcessId(h, &mut pid) == 0 || pid != std::process::id() {
            return None;
        }
        let (&dest, _) = c
            .hosts
            .handles
            .iter()
            .find(|&(&win, &v)| win != self_id && v == h as isize)?;
        let list = c.hosts.drop.get(&dest)?;
        if ScreenToClient(h, &mut screen) == 0 || list.scale <= 0. {
            return None;
        }
        list.workspaces
            .iter()
            .find(|(_, r)| r.contains(screen.x as f32 / list.scale, screen.y as f32 / list.scale))
            .map(|v| v.0)
    }
}
fn zone(area: Rect, point: (f32, f32)) -> Option<(Rect, bool, bool)> {
    let (x, y) = point;
    if !area.contains(x, y) || area.w < 300. || area.h < 190. {
        return None;
    }
    let middle_x = x >= area.x + area.w * 0.23 && x <= area.right() - area.w * 0.23;
    let middle_y = y >= area.y + area.h * 0.22 && y <= area.bottom() - area.h * 0.22;
    let strip = (area.w * 0.13).clamp(42., 156.);
    let band = (area.h * 0.15).clamp(40., 110.);
    if middle_y && x - area.x < strip {
        return Some((area.left(strip), false, true));
    }
    if middle_y && area.right() - x < strip {
        return Some((area.tail(strip), false, false));
    }
    if middle_x && y - area.y < band {
        return Some((area.top(band), true, true));
    }
    if middle_x && area.bottom() - y < band {
        return Some((area.last(band), true, false));
    }
    None
}
impl Shell {
    pub fn begin_drag(&mut self, hit: &Hit) {
        let c = self.shared.borrow();
        let b = &c.b;
        self.surfaces.drag = match hit.action {
            Intent::Gap(_) => b
                .space(self.ws)
                .map(|s| Preview::Ratio(s.id, s.ratio, s.ratio)),
            Intent::ResizeDock => {
                let layout = b.layout(self.ws);
                let width = self
                    .dock
                    .as_ref()
                    .and_then(|v| v.1.what.tool())
                    .and_then(|k| layout.dock_widths.get(&k))
                    .copied()
                    .unwrap_or(layout.dock_width);
                Some(Preview::Dock(b.prefs.layout, width, width))
            }
            Intent::Quick(..) | Intent::Group(_) => {
                Some(Preview::Categories(b.prefs.categories.clone()))
            }
            Intent::Choose(id) => Some(Preview::Tabs(self.selected_tabs(b, id))),
            Intent::Space(_) => Some(Preview::Spaces(b.workspaces.iter().map(|s| s.id).collect())),
            _ => None,
        }
    }
    pub fn drag_move(&mut self, action: &Intent) {
        match (action, &mut self.surfaces.drag) {
            (Intent::Gap(vertical), Some(Preview::Ratio(_, _, v))) => {
                let r = self.grid.page;
                let k = if *vertical {
                    (self.mouse.0 - r.x) / r.w.max(1.)
                } else {
                    (self.mouse.1 - r.y) / r.h.max(1.)
                };
                *v = (k * 1000.).clamp(150., 850.) as u16
            }
            (Intent::ResizeDock, Some(Preview::Dock(_, _, v))) => {
                if let Some((side, bounds)) = self
                    .dock
                    .as_ref()
                    .map(|(side, l)| (*side, l.bounds))
                    .or_else(|| {
                        self.surfaces
                            .lens
                            .and_then(|l| l.dock.map(|s| (s, l.bounds)))
                    })
                {
                    let x = if side == Side::Left {
                        self.mouse.0 - bounds.x
                    } else {
                        bounds.right() - self.mouse.0
                    };
                    *v = x.clamp(312., 980.) as u16
                }
            }
            _ => {}
        }
    }
    pub fn drag_end(
        &mut self,
        from: Intent,
        dest: Option<Hit>,
        anchor: Rect,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let shared = self.shared.clone();
        let mut c = shared.borrow_mut();
        let preview = self.surfaces.drag.take();
        let in_window = self.grid.screen.contains(self.mouse.0, self.mouse.1);
        if !w.is_window_active() && !cfg!(feature = "qa") {
            return Ok(());
        }
        if matches!(from, Intent::SpaceOp(Op::Handle)) && self.surfaces.lens.is_some() {
            if let Some((_, stacked, first)) = zone(self.grid.page, self.mouse) {
                self.surface_action(&mut c, Op::Compare, anchor, 1, w, cx)?;
                if let Some(ws) = c.b.space_mut(self.ws) {
                    ws.stacked = stacked;
                    if first {
                        ws.split.reverse()
                    }
                }
                c.changed()
            }
            return Ok(());
        }
        let mut dst = dest.map(|v| v.action);
        if !in_window && let Some(dest) = cross_space(&c, w, self.id, self.mouse) {
            dst = Some(Intent::Space(dest))
        }
        match (preview, from, dst) {
            (Some(Preview::Ratio(id, old, value)), Intent::Gap(_), _) if in_window => {
                let ws =
                    c.b.space_mut(id)
                        .filter(|v| v.ratio == old)
                        .ok_or("分屏比例已被其他操作修改")?;
                ws.ratio = value
            }
            (Some(Preview::Dock(index, old, value)), Intent::ResizeDock, _) if in_window => {
                if c.skin.saving() {
                    return Err("保存中，稍后可调整面板宽度".into());
                }
                let tool = self.dock.as_ref().and_then(|v| v.1.what.tool());
                let layout = c.b.layout(self.ws);
                let before = tool
                    .and_then(|t| layout.dock_widths.get(&t))
                    .copied()
                    .unwrap_or(layout.dock_width);
                if index != c.b.prefs.layout || before != old {
                    return Err("布局已变化，拖动已取消".into());
                }
                let layout = c.b.edit_layout(self.ws);
                if let Some(t) = tool {
                    layout.dock_widths.insert(t, value);
                } else {
                    layout.dock_width = value
                }
            }
            (
                Some(Preview::Tabs(ids)),
                Intent::Choose(_),
                Some(Intent::Choose(to) | Intent::Close(to)),
            ) => {
                let task = if self.mods.shift && ids.len() == 1 {
                    GroupOp::Pair(vec![to, ids[0]])
                } else {
                    GroupOp::Resort(ids, to)
                };
                return self.group_action(&mut c, Op::Group(task), anchor, 0, w, cx);
            }
            (Some(Preview::Tabs(ids)), Intent::Choose(_), Some(Intent::Space(ws))) => {
                return self.group_action(
                    &mut c,
                    Op::Group(GroupOp::MultiTo(ids, ws)),
                    anchor,
                    0,
                    w,
                    cx,
                );
            }
            (Some(Preview::Tabs(ids)), Intent::Choose(id), _) => {
                if let Some((_, stacked, first)) = zone(self.grid.page, self.mouse) {
                    let a = if ids.len() == 1 {
                        GroupOp::SplitDrop(id, stacked, first)
                    } else {
                        GroupOp::Pair(ids)
                    };
                    return self.group_action(&mut c, Op::Group(a), anchor, 0, w, cx);
                }
                return Ok(());
            }
            (Some(Preview::Spaces(list)), Intent::Space(a), Some(Intent::Space(b))) => {
                if list != c.b.workspaces.iter().map(|s| s.id).collect::<Vec<_>>() {
                    return Err("工作区已变化，拖动已取消".into());
                }
                let src = c.b.space(a).ok_or("原工作区已关闭")?.window;
                let dest = c.b.space(b).ok_or("目标工作区已关闭")?.window;
                if src != self.id {
                    return Err("工作区归属已变化".into());
                }
                if dest != src {
                    if c.b
                        .workspaces
                        .iter()
                        .filter(|v| v.window == self.id)
                        .count()
                        == 1
                    {
                        return self.window_action(&mut c, Op::Merge(dest), anchor, w, cx);
                    }
                    self.send_workspace(&mut c, a, dest, cx)?;
                }
                let i = list.iter().position(|&id| id == a).unwrap();
                let j = list.iter().position(|&id| id == b).unwrap();
                let item = c.b.workspaces.remove(i);
                c.b.workspaces.insert(j, item)
            }
            (Some(Preview::Spaces(_)), Intent::Space(id), _) if !in_window => {
                if self.mouse.0 < -36.
                    || self.mouse.1 < -36.
                    || self.mouse.0 > self.grid.screen.right() + 36.
                    || self.mouse.1 > self.grid.screen.bottom() + 36.
                {
                    return self.execute(&mut c, Intent::SpaceWindow(id), anchor, 0, w, cx);
                }
                return Ok(());
            }
            (Some(Preview::Categories(original)), from, Some(to)) => {
                return self.directory_drop(&mut c, original, from, to);
            }
            _ => return Ok(()),
        }
        c.changed();
        Ok(())
    }

    pub fn draw_drag(
        &self,
        p: Palette,
        c: &Core,
        planes: &mut Vec<Plane>,
        overlays: &mut Vec<(Rect, f32)>,
    ) {
        let Some(press) = self.pressed.as_ref().filter(|v| v.drag) else {
            return;
        };
        let mut f = Plane::new(3, &None, &None, &None);
        let mut caption = "松开放置 · Esc 取消";
        match press.hit.action {
            Intent::Choose(_) | Intent::SpaceOp(Op::Handle) => {
                if c.b.current(self.ws).is_some_and(|v| !v.internal()) {
                    let a = self.grid.page;
                    if let Some((zone, stacked, first)) = zone(a, self.mouse) {
                        let face = zone.inset(6., 7.);
                        f.art
                            .edge(face, p.radius, mix(p.panel, p.focus, 0.19), p.focus, 1.8);
                        let name = match (stacked, first) {
                            (true, true) => "上方",
                            (true, false) => "下方",
                            (false, true) => "左侧",
                            _ => "右侧",
                        };
                        f.art.middle(face, name, 14., 600., p.text);
                        overlays.push((face, p.radius))
                    }
                }
                caption = "拖至页面边缘分屏，也可放到工作区"
            }
            Intent::Space(_) => caption = "调整顺序 · 拖出窗口分离",
            Intent::ResizeDock | Intent::Gap(_) => return,
            _ => {}
        }
        let r =
            rect(self.mouse.0, self.mouse.1, 1., 1.).floating(self.grid.screen, 265., 42., false);
        f.art.edge(r, 8., p.panel, p.focus, 1.);
        f.art.middle(r.inset(8., 0.), caption, 13., 520., p.text);
        overlays.push((r, 8.));
        planes.push(f)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split_requires_explicit_release() {
        let r = rect(10., 20., 885., 680.);
        assert_eq!(
            zone(r, (12., 315.)).map(|(_, s, f)| (s, f)),
            Some((false, true))
        );
        assert_eq!(
            zone(r, (425., 695.)).map(|(_, s, f)| (s, f)),
            Some((true, false))
        );
        assert!(zone(r, (500., 400.)).is_none());
        assert!(zone(r, (9., 300.)).is_none());
    }
}
