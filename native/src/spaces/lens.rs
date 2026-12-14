use super::*;

impl Shell {
    pub fn begin_reading(
        &mut self,
        c: &mut Core,
        target: Target,
        url: &str,
        way: Way,
        r: Rect,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let url = navigation::checked_web(url)?;
        let t = c.b.resolve(target)?;
        if way == Way::Tab {
            let id =
                c.b.open(target.workspace, &url, Some(target.tab), false, true)?;
            self.stack.clear();
            self.activate_owned(c, id, w, cx)?;
            return Ok(());
        }
        if way != Way::Little && self.surfaces.lens.is_some() {
            return Err("当前查阅页仍在使用。请先收回、转为标签或另开小窗".into());
        }
        if !self.surfaces.form.main() && way != Way::Little {
            return Err("请先转为标签，再打开预览".into());
        }
        if target.workspace != t.workspace || t.environment != target.environment {
            return Err("原身份已经变化".into());
        }
        let page = c.b.glance(target, &url, self.id)?;
        let lens = Lens::new(page, target, way, r);
        if way == Way::Little {
            if let Err(err) = self.little_window(c, lens, cx) {
                let _ = c.b.close(page, false);
                return Err(err);
            }
        } else {
            self.surfaces.lens = Some(lens);
            self.for_shell(w, cx);
            self.to_page = Some(page)
        }
        self.stack.clear();
        self.keyboard = None;
        c.changed();
        Ok(())
    }
    pub fn activate_owned(
        &mut self,
        c: &mut Core,
        id: Id,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let t = c.b.tab(id).ok_or("原标签已关闭")?;
        if t.transient.is_some() {
            return Err("请从原查阅窗口操作".into());
        }
        let ws = t.workspace;
        let owner = c.b.space(ws).ok_or("找不到原工作区")?.window;
        c.b.focus_in(ws, id)?;
        if owner == self.id {
            self.ws = ws;
            c.b.switch(ws)?;
            self.for_shell(w, cx);
            self.to_page = Some(id);
        } else if w.is_window_active() {
            c.notify(owner, Notice::Switch(ws))
        }
        self.stack.clear();
        c.changed();
        Ok(())
    }
    pub fn child_lens(
        &mut self,
        c: &mut Core,
        parent: Target,
        child: Id,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        if !c
            .b
            .tab(child)
            .is_some_and(|t| t.transient == Some(self.id) && t.source == Some(parent.tab))
        {
            return Ok(());
        }
        let Some(lens) = self.surfaces.lens.filter(|l| {
            l.tab == parent.tab
                && c.b.resolve(parent).is_ok()
                && !self.surfaces.closing
                && self.stack.is_empty()
                && self.surfaces.parents.len() < 8
                && c.life.interactive()
                && self.focused(w, cx) != Some(Field::Lens)
        }) else {
            c.close(child, false)?;
            self.say("当前查阅页已改变或正在编辑，已拦下新窗口");
            return Ok(());
        };
        self.surfaces.parents.insert(child, lens);
        self.surfaces.lens = Some(Lens {
            tab: child,
            active: true,
            ..lens
        });
        self.for_shell(w, cx);
        self.to_page = Some(child);
        self.keyboard = None;
        c.grant_end(parent.tab);
        c.repaint();
        Ok(())
    }
    fn resume_parent(&mut self, c: &mut Core, child: Id, w: &mut Window, cx: &mut Cx) -> bool {
        let Some(l) = self
            .surfaces
            .parents
            .remove(&child)
            .filter(|l| c.b.tab(l.tab).is_some_and(|t| t.transient == Some(self.id)))
        else {
            return false;
        };
        self.stack.clear();
        if self.surfaces.lens.is_some_and(|active| active.tab != child) {
            self.surfaces.hidden = Some(l);
            self.say("前一页仍在网页面板，可从窗口菜单恢复");
        } else {
            self.surfaces.lens = Some(l);
            self.for_shell(w, cx);
            self.to_page = Some(l.tab);
        }
        c.repaint();
        true
    }
    pub fn lens_closed(&mut self, c: &mut Core, id: Id, w: &mut Window, cx: &mut Cx) {
        // window.close from an authentication popup can arrive before Esc.
        if let Some(&next) = self
            .surfaces
            .parents
            .iter()
            .find(|(_, l)| l.tab == id)
            .map(|(child, _)| child)
        {
            if let Some(earlier) = self.surfaces.parents.remove(&id) {
                self.surfaces.parents.insert(next, earlier);
            } else {
                self.surfaces.parents.remove(&next);
            }
            return;
        }
        if self.surfaces.hidden.is_some_and(|l| l.tab == id) {
            self.surfaces.hidden = self.surfaces.parents.remove(&id);
            return;
        }
        if self.surfaces.lens.is_some_and(|l| l.tab == id) {
            self.surfaces.lens = None
        }
        self.resume_parent(c, id, w, cx);
    }
    pub fn lens_unsaved(&self, c: &Core, id: Id) -> bool {
        c.b.tab(id).is_some_and(|t| {
            t.act.dirty
                || t.act.transferring
                || t.act.controlled
                || t.act.captures > 0
                || t.act.playing
                || t.act.non_replayable
                || t.protected
                || t.tier != Tier::Today
                || c.lab_holds(id)
        })
    }
    fn return_reader(&mut self, c: &mut Core, lens: Lens, w: &mut Window, cx: &mut Cx) -> Fallible {
        self.stack.clear();
        if self.surfaces.little() {
            self.surfaces.closing = true;
            return self.request_exit(c, w, cx);
        }
        self.for_shell(w, cx);
        let origin = c.b.resolve(lens.origin).ok().filter(|t| {
            c.b.space(self.ws)
                .is_some_and(|s| s.active == t.id || s.split.contains(&t.id))
        });
        if let Some(t) = origin {
            let id = t.id;
            c.b.focus_in(self.ws, id)?;
            self.to_page = Some(id)
        } else {
            self.say("出发页已变化，保留当前阅读位置")
        }
        c.changed();
        Ok(())
    }
    pub fn close_lens(
        &mut self,
        c: &mut Core,
        confirmed: bool,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        if self.surfaces.little() && self.confirm_notes(c, Intent::Exit, w, cx) {
            return Ok(());
        }
        let l = self.surfaces.lens.ok_or("查阅页已收回")?;
        if c.b.tab(l.tab).is_some_and(|t| t.transient == Some(self.id)) {
            if !confirmed && self.lens_unsaved(c, l.tab) {
                let origin = c.b.tab(l.tab).unwrap().target();
                let trigger = key(Op::Close);
                let pos = self.anchor(&trigger);
                self.for_shell(w, cx);
                self.stack.push(Layer::new(
                    Sheet::Confirm(Confirm::CloseLens(l.tab)),
                    trigger,
                    pos,
                    origin,
                    None,
                ));
                return Ok(());
            }
            let retain = c.b.prefs.hands.archive_mini
                && l.way == Way::Little
                && !c.b.private(l.tab)
                && c.b
                    .tab(l.tab)
                    .is_some_and(|t| t.act.get_document && !t.act.dirty && persistable_url(&t.url));
            if retain {
                c.b.promote(l.tab, self.id)?;
            }
            c.close(l.tab, retain)?;
        }
        self.surfaces.lens = None;
        if self.resume_parent(c, l.tab, w, cx) {
            return Ok(());
        }
        self.return_reader(c, l, w, cx)
    }
    pub fn end_temporary_comparison(
        &mut self,
        c: &mut Core,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let Some(l) = self.surfaces.comparison.take() else {
            c.b.unpair(self.ws)?;
            self.stack.clear();
            c.changed();
            return Ok(());
        };
        if !c
            .b
            .space(self.ws)
            .is_some_and(|s| s.split.contains(&l.tab) && s.split.contains(&l.origin.tab))
        {
            return Err("对照组已拆开，两页分别保留".into());
        }
        c.b.unpair(self.ws)?;
        if !self.lens_unsaved(c, l.tab) && c.b.tab(l.tab).is_some_and(Tab::can_park) {
            c.close(l.tab, true)?
        } else {
            self.say("查阅页仍在使用，已保留为独立标签")
        }
        if self.resume_parent(c, l.tab, w, cx) {
            return Ok(());
        }
        if c.b.resolve(l.origin).is_ok() {
            self.activate_owned(c, l.origin.tab, w, cx)?
        }
        c.changed();
        Ok(())
    }
    pub fn lens_action(
        &mut self,
        c: &mut Core,
        a: Op,
        r: Rect,
        d: u8,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        match a {
            Op::Open(way) | Op::OpenCopy(way) => {
                let target = self
                    .pop()
                    .filter(|_| d > 0)
                    .map(|l| l.target)
                    .or_else(|| self.context_tab(&c.b).map(Tab::target))
                    .ok_or("原页面已关闭")?;
                let t = c.b.resolve(target)?;
                let url = if matches!(a, Op::OpenCopy(_)) {
                    if !t.act.get_document || t.act.non_replayable || t.act.dirty {
                        return Err("此页不能安全另开副本".into());
                    }
                    t.url.clone()
                } else {
                    let raw = self.text(Field::Lookup, cx);
                    if raw.trim().is_empty() {
                        return Err("请输入要查阅的地址或搜索词".into());
                    }
                    navigation::classify(&raw, c.b.engine(self.ws).2, &c.b.prefs.aliases)?
                };
                let anchor = self.stack.first().map_or(r, |l| l.fallback);
                return self.begin_reading(c, target, &url, way, anchor, w, cx);
            }
            Op::Close | Op::BackToOrigin => return self.close_lens(c, false, w, cx),
            Op::Handle => return Ok(()),
            Op::SideRestore => {
                if self.surfaces.lens.is_some() {
                    return Err("请先处理当前查阅页".into());
                }
                let l = self.surfaces.hidden.take().ok_or("未收起网页面板")?;
                if !c.b.tab(l.tab).is_some_and(|t| t.transient == Some(self.id)) {
                    return Err("原网页已经关闭".into());
                }
                self.surfaces.lens = Some(l);
                self.stack.clear();
                self.to_page = Some(l.tab);
                c.repaint();
                return Ok(());
            }
            Op::SideEntry(index) => {
                let url =
                    c.b.prefs
                        .sites
                        .get(index)
                        .ok_or("侧栏站点已移除")?
                        .url
                        .clone();
                let target = self.pop().ok_or("面板已关闭")?.target;
                let anchor = self.stack.first().map_or(r, |l| l.fallback);
                return self.begin_reading(c, target, &url, Way::Web, anchor, w, cx);
            }
            Op::DeleteSide(i) => {
                if i >= c.b.prefs.sites.len() {
                    return Err("此项已移除".into());
                }
                c.b.prefs.sites.remove(i);
                c.changed();
                return Ok(());
            }
            _ => {}
        }
        let mut l = self.surfaces.lens.ok_or("原查阅页已收回")?;
        let t =
            c.b.tab(l.tab)
                .filter(|t| t.transient == Some(self.id))
                .ok_or("查阅页归属已变化")?;
        let current = t.target();
        match a {
            Op::Promote => {
                if self.surfaces.little() && self.confirm_notes(c, key(Op::Promote), w, cx) {
                    return Ok(());
                }
                c.b.promote(l.tab, self.id)?;
                self.surfaces.lens = None;
                if self.resume_parent(c, l.tab, w, cx) {
                    self.say("已转为正式标签，返回前一页");
                    c.changed();
                    return Ok(());
                }
                self.activate_owned(c, l.tab, w, cx)?;
                if self.surfaces.little() {
                    self.surfaces.closing = true;
                    self.request_exit(c, w, cx)?
                }
                return Ok(());
            }
            Op::Compare => {
                let origin = c.b.resolve(l.origin)?;
                if origin.internal()
                    || origin.transient.is_some()
                    || t.internal()
                    || self.surfaces.little()
                {
                    return Err("需要一张正式原文与一张网页查阅页".into());
                }
                let ws = origin.workspace;
                if c.b.space(ws).is_none_or(|s| s.window != self.id) || self.ws != ws {
                    return Err("出发页已移到其他工作区，请先转为标签".into());
                }
                c.b.promote(l.tab, self.id)?;
                if let Err(err) = c.b.pair(ws, vec![l.origin.tab, l.tab], false) {
                    if let Some(t) = c.b.tab_mut(l.tab) {
                        t.transient = Some(self.id)
                    }
                    return Err(err);
                }
                c.b.focus_in(ws, l.tab)?;
                self.surfaces.comparison = Some(l);
                self.surfaces.lens = None;
                self.stack.clear();
                self.to_page = Some(l.tab);
                c.changed();
                return Ok(());
            }
            Op::Little if !self.surfaces.little() => {
                self.little_window(c, l, cx)?;
                self.surfaces.lens = None;
                self.stack.clear();
                self.resume_parent(c, l.tab, w, cx);
                c.repaint();
                return Ok(());
            }
            Op::Attach(side) => {
                if self.dock.is_some() {
                    return Err("已有工具停靠，请先收回或分离该面板".into());
                }
                l.way = Way::Web;
                l.dock = Some(side);
                l.active = true
            }
            Op::Detach => {
                l.dock = None;
                l.active = true
            }
            Op::ConvertWeb => {
                l.way = Way::Web;
                l.dock = None
            }
            Op::SetAside => {
                if self.surfaces.hidden.is_some() {
                    return Err("已有一个收起的网页。请先恢复后处理".into());
                }
                if self.lens_unsaved(c, l.tab) {
                    return Err("此页有输入、播放或任务，请先转为标签".into());
                }
                l.dock = None;
                l.active = true;
                self.surfaces.hidden = Some(l);
                self.surfaces.lens = None;
                return self.return_reader(c, l, w, cx);
            }
            Op::Tool(Tool::Back) if !t.act.back && self.surfaces.parents.contains_key(&l.tab) => {
                return self.close_lens(c, false, w, cx);
            }
            Op::Tool(k) => {
                l.active = true;
                self.surfaces.lens = Some(l);
                return self.execute(c, Intent::Tool(k), r, 0, w, cx);
            }
            Op::BookmarkPanel => {
                if c.b.private(t.id)
                    || !t.act.get_document
                    || !persistable_url(&t.url)
                    || t.internal()
                {
                    return Err("此页不能固定为侧栏站点".into());
                }
                if c.b.prefs.sites.iter().any(|v| v.url == t.url) {
                    return Err("已在常用侧栏中".into());
                }
                let link = navigation::Link {
                    name: t.display().chars().take(52).collect(),
                    url: t.url.clone(),
                };
                c.b.prefs.sites.push(link);
                self.say("已固定到网页面板")
            }
            Op::Send(ws) => {
                if !t.act.get_document {
                    return Err("请先完成普通网址加载".into());
                }
                let id = c.b.reopen_in(current.tab, ws)?;
                self.activate_owned(c, id, w, cx)?;
                self.say("已在目标环境另开，原页面仍保留")
            }
            _ => return Err("请从当前查阅页操作".into()),
        }
        self.stack.clear();
        self.surfaces.lens = Some(l);
        c.changed();
        Ok(())
    }
}

fn bounds(l: Lens, g: &Grid) -> Rect {
    if l.way == Way::Little {
        return g.screen;
    }
    if l.dock.is_some()
        && let Some(a) = g.dock
    {
        return a;
    }
    let area = g.screen.inset(12., 10.);
    let width = if l.way == Way::Web {
        (area.w * 0.33).clamp(376., 552.)
    } else {
        (area.w * 0.71).clamp(528., 1010.)
    }
    .min(area.w);
    let height = (area.h * 0.81).max(424.).min(area.h);
    let gap = if l.way == Way::Peek { 18. } else { 0. };
    let x = if l.anchor.cx() <= area.cx() {
        l.anchor.x + gap
    } else {
        l.anchor.right() - width - gap
    };
    let y = if l.way == Way::Peek {
        l.anchor.cy() - height * 0.36
    } else {
        l.anchor.bottom() + 4.
    };
    rect(
        x.clamp(area.x, (area.right() - width).max(area.x)),
        y.clamp(area.y, (area.bottom() - height).max(area.y)),
        width,
        height,
    )
}
fn tool(l: &mut Plane, p: Palette, r: Rect, op: Intent, glyph: &str, name: &str, active: bool) {
    let hot = l.hot(&op);
    if hot || active {
        l.art.box_(
            r.pad(1.5),
            if p.lumen { 8. } else { 4. },
            if active { p.soft } else { p.raised },
        )
    }
    l.art.icon(
        r,
        glyph,
        if glyph.chars().count() > 1 { 13. } else { 16. },
        if active || hot { p.accent } else { p.text },
    );
    l.hit(r, op, name)
}
impl Shell {
    pub fn render_lens(
        &mut self,
        c: &Core,
        p: Palette,
        planes: &mut Vec<Plane>,
        web: &mut Vec<(Id, Rect)>,
        focused: Option<Field>,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        let Some(mut lens) = self.surfaces.lens else {
            return;
        };
        let Some(t) = c.b.tab(lens.tab).filter(|t| t.transient == Some(self.id)) else {
            self.surfaces.lens = None;
            return;
        };
        let g = &self.grid;
        let mut l = Plane::new(1, &self.hover, &self.pressed, &self.keyboard);
        let box_ = bounds(lens, g);
        let mini = lens.way == Way::Little;
        let dock = lens.dock.is_some() && !g.compact_dock;
        let radius = if dock || mini {
            0.
        } else if p.lumen {
            16.
        } else {
            8.
        };
        if !dock && !mini {
            l.hit(g.screen, key(Op::BackToOrigin), "返回出发页");
            l.art.shade(box_, radius, 0x02173367, 28., 8.)
        }
        let env = c.b.env(t.environment).unwrap();
        let color = c.b.space(t.workspace).map_or(p.accent, |s| solid(s.color));
        let accent = legible(color, p.panel, 4.5);
        let surface = if p.lumen {
            mix(p.panel, color, 0.12)
        } else {
            p.panel
        };
        l.art.edge(
            box_,
            radius,
            surface,
            if p.lumen {
                mix(p.focus, p.line, 0.43)
            } else {
                p.line
            },
            1.,
        );
        l.hit(box_, Intent::None, "");
        let title = box_.top(40.).inset(9., 3.);
        let mut end = title.right();
        let mut tail = |id: Intent, glyph: &str, name: &str, active: bool| {
            end -= 34.;
            tool(
                &mut l,
                p,
                rect(end, title.y, 34., title.h),
                id,
                glyph,
                name,
                active,
            )
        };
        let nested = self.surfaces.parents.contains_key(&lens.tab);
        tail(
            key(Op::Close),
            "×",
            if nested {
                "收回并返回前一页"
            } else {
                "关闭查阅页"
            },
            false,
        );
        if mini {
            tail(
                key(Op::Top),
                "◆",
                "切换置顶",
                c.hosts.top.contains(&self.id),
            );
            if box_.w >= 590. {
                tail(Intent::Maximize, "□", "最大化或还原", false);
                tail(Intent::Minimize, "—", "最小化", false)
            }
        } else if lens.way == Way::Web {
            if lens.dock.is_some() {
                tail(key(Op::Detach), "↗", "取消停靠", false)
            } else {
                tail(key(Op::Attach(Side::Right)), "◨", "固定到右侧", false);
                tail(key(Op::Attach(Side::Left)), "◧", "固定到左侧", false)
            }
            if box_.w > 390. {
                tail(key(Op::SetAside), "—", "收起并保留网页", false)
            }
        } else {
            tail(key(Op::Little), "↗", "转为 Little Zhi", false);
            tail(key(Op::Compare), "◫", "并排核对", false)
        }
        tail(key(Op::Promote), "▣", "转为正式标签", false);
        let name = if nested {
            "引文查阅"
        } else {
            match lens.way {
                Way::Web => "网页面板",
                Way::Little => "Little Zhi",
                _ => "临时查阅",
            }
        };
        let drag = title.left(end - title.x - 2.);
        l.art.box_(
            drag.left(5.).inset(0., 7.),
            2.,
            if p.lumen { p.focus } else { accent },
        );
        l.art.left(
            drag.skip(12.),
            format!(
                "{name}  ·  {}  ·  {}",
                c.b.identity_label(env.id),
                env.label()
            ),
            13.,
            600.,
            p.text,
        );
        l.hit(
            drag,
            if mini { Intent::Move } else { key(Op::Handle) },
            format!("{name}  ·  {}", t.display()),
        );
        let controls = box_.below(40.).top(43.).inset(9., 2.);
        let mut x = controls.x;
        for k in [Tool::Back, Tool::Forward, Tool::Reload] {
            if k == Tool::Forward && box_.w < 410. {
                continue;
            }
            tool(
                &mut l,
                p,
                rect(x, controls.y, 33., controls.h),
                key(Op::Tool(k)),
                k.icon(),
                k.label(),
                false,
            );
            x += 33.
        }
        let mut last = controls.right();
        let shortcuts = [
            Tool::Windows,
            Tool::Note,
            Tool::Read,
            Tool::Translate,
            Tool::Ai,
            Tool::Screenshot,
        ];
        for (i, k) in shortcuts.into_iter().enumerate() {
            if i > 0 && last - x < 216. {
                break;
            }
            last -= 36.;
            tool(
                &mut l,
                p,
                rect(last, controls.y, 36., controls.h),
                key(Op::Tool(k)),
                if i == 0 { "···" } else { k.icon() },
                k.label(),
                false,
            )
        }
        let addr = rect(x + 3., controls.y + 2., last - x - 8., controls.h - 4.);
        let fill = if p.dark {
            mix(p.panel, BLACK, 0.13)
        } else {
            WHITE
        };
        l.art.edge(
            addr,
            if p.lumen { 9. } else { 4. },
            fill,
            if focused == Some(Field::Lens) {
                p.focus
            } else {
                p.outline
            },
            1.,
        );
        l.field(addr.inset(9., 3.), Field::Lens, 13., p.text);
        let foot = box_
            .last(if mini || box_.w > 519. { 34. } else { 30. })
            .inset(10., 2.);
        let mut tail = foot.right();
        if lens.way == Way::Web {
            tail -= 48.;
            tool(
                &mut l,
                p,
                rect(tail, foot.y, 48., foot.h),
                key(Op::BookmarkPanel),
                "☆",
                "固定此侧栏站点",
                false,
            )
        }
        if foot.w >= 420. {
            for (delta, text) in [(10, "＋"), (-10, "−")] {
                tail -= 32.;
                tool(
                    &mut l,
                    p,
                    rect(tail, foot.y, 32., foot.h),
                    Intent::Pick(Pick::Zoom(delta)),
                    text,
                    "缩放当前页",
                    false,
                )
            }
        }
        let where_ = foot.left(tail - foot.x - 2.);
        let domain = if t.url == HOME {
            "尚未访问网页".to_owned()
        } else {
            navigation::host(&t.url)
        };
        let verified = if env.ready() {
            "已确认"
        } else {
            "未确认"
        };
        l.art.left(
            where_,
            format!(
                "{}  ·  {}  ·  {verified}",
                if c.b.private(t.id) { "无痕" } else { "◇" },
                domain
            ),
            12.5,
            520.,
            if env.ready() { p.muted } else { p.warn },
        );
        l.hit(
            where_,
            Intent::Show(Sheet::Route(env.id)),
            c.b.identity_label(env.id),
        );
        let webbox = box_
            .inset(if mini { 0. } else { 2. }, 0.)
            .below(88.)
            .cut(box_.bottom() - foot.y + 3.);
        lens.bounds = box_;
        lens.slot = webbox;
        if t.act.loading && p.lumen {
            l.art.sheen(webbox.top(2.), 1., p.focus, p.soft, 90., CLEAR)
        }
        if t.url == HOME {
            let mark = webbox.mid(72., 72.).moved(0., -37.);
            if p.lumen {
                l.art.shade(mark, 36., opacity(p.focus, 42), 18., 6.);
                l.art
                    .sheen(mark, 36., 0x904559ff, 0x2c202fff, 148., 0xffffff4a);
            } else {
                l.art.edge(mark, 14., p.selected, p.outline, 1.);
                l.art.box_(mark.last(3.).inset(11., 0.), 1., p.on);
            }
            l.art.middle(
                mark,
                "Z",
                34.,
                if p.lumen { 760. } else { 440. },
                if p.lumen { WHITE } else { p.on },
            );
            let title = webbox
                .inset(12., 0.)
                .mid(webbox.w - 24., 33.)
                .moved(0., 22.);
            l.art.middle(title, "Little Zhi", 20., 560., p.text);
            l.art.middle(
                title.moved(0., 32.),
                "在上方输入网址或搜索词",
                14.,
                400.,
                p.muted,
            );
            l.describe(
                title,
                "Little Zhi，在上方输入网址或搜索词",
                g::Role::Heading,
            )
        } else if !t.act.error.is_empty() || !env.ready() {
            if c.network_waiting(env.id) {
                l.art
                    .middle(webbox.inset(10., 0.), "正在核对线路…", 13., 500., p.muted)
            } else {
                crate::shell::problem::show(&mut l, webbox, p, &c.b, t, !env.ready())
            }
        } else {
            web.push((lens.tab, webbox))
        }
        if let Some(side) = lens.dock {
            let handle = if side == Side::Left {
                box_.tail(5.)
            } else {
                box_.left(5.)
            };
            l.hit(handle, Intent::ResizeDock, "调整网页面板")
        }
        if t.url != HOME && focused != Some(Field::Lens) && self.text(Field::Lens, cx) != t.url {
            self.set(Field::Lens, t.url.clone(), w, cx)
        }
        self.surfaces.lens = Some(lens);
        planes.push(l)
    }
    pub fn lens_key(
        &mut self,
        keyname: &str,
        ctrl: bool,
        alt: bool,
        shift: bool,
        w: &mut Window,
        cx: &mut Cx,
    ) -> bool {
        if !self.stack.is_empty() || self.surfaces.target().is_none() {
            return false;
        }
        let a = match (ctrl, alt, shift, keyname) {
            (false, false, false, "escape") if self.focused(w, cx).is_some() => {
                self.for_shell(w, cx);
                cx.notify();
                return true;
            }
            (_, _, _, "escape") if self.chrome.web_full => return false,
            (false, false, false, "escape") | (true, false, false, "w") => key(Op::Close),
            (false, true, false, "left") => key(Op::Tool(Tool::Back)),
            (true, false, false, "l") => Intent::Focus(Field::Lens),
            (true, false, true, "enter") => key(Op::Promote),
            (true, false, false, "\\") if !self.surfaces.little() => key(Op::Compare),
            (true, false, false, "t" | "n") => key(Op::Promote),
            _ => return false,
        };
        self.run(a.clone(), self.anchor(&a), 1, w, cx);
        true
    }
    pub fn lens_input(&mut self, c: &mut Core, w: &mut Window, cx: &mut Cx) -> Fallible {
        let t = self.surfaces.lens.ok_or("查阅页已收回")?.tab;
        let input = self.text(Field::Lens, cx);
        let url = navigation::classify(&input, c.b.engine(self.ws).2, &c.b.prefs.aliases)?;
        c.navigate(t, &navigation::checked_web(&url)?)?;
        self.for_shell(w, cx);
        self.to_page = Some(t);
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::prefs::Style;
    #[test]
    fn reading_bounds_stay_inside_the_source_window() {
        for (w, h) in [(504., 378.), (870., 548.), (1280., 760.), (3840., 2160.)] {
            let b = Browser::default();
            let g = Grid::new(w, h, 1, Style::Lumen, b.layout(1), None, false, false);
            for x in [0., w / 2., w - 1.] {
                for way in [Way::Peek, Way::Web, Way::Little] {
                    let l = Lens::new(
                        2,
                        b.current(1).unwrap().target(),
                        way,
                        rect(x, h - 1., 1., 1.),
                    );
                    let v = bounds(l, &g);
                    assert!(v.fits(g.screen) && v.w > 300. && v.h > 260.);
                }
            }
        }
    }
    #[test]
    fn preview_is_not_a_session_or_a_second_owner() {
        let mut b = Browser::default();
        let origin = b.current(1).unwrap().target();
        let id = b.glance(origin, "https://reading.invalid/", 4).unwrap();
        assert_eq!(b.current(1).unwrap().target(), origin);
        assert!(b.focus_in(1, id).is_err() && b.promote(id, 3).is_err());
        assert!(b.snapshot().tab(id).is_none());
        let page = b.tab_mut(id).unwrap();
        page.act.doc = 11;
        page.act.dirty = true;
        page.scroll = 242;
        b.promote(id, 4).unwrap();
        b.focus_in(1, id).unwrap();
        let t = b.current(1).unwrap();
        assert!(t.act.dirty && t.act.doc == 11 && t.scroll == 242);
    }
}
