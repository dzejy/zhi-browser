use super::*;
use crate::panel::can_dock;
use Presentation::{Child, Held, Near, Page};
fn preference(c: &mut Core, ws: Id, t: Tool, side: Option<Side>) {
    let layout = if c.b.space(ws).is_some_and(|s| s.layout.is_some()) {
        c.b.space_mut(ws).unwrap().layout.as_mut().unwrap()
    } else {
        c.b.prefs.current_mut()
    };
    if let Some(side) = side {
        layout.docks.insert(t, side);
    } else {
        layout.docks.remove(&t);
    }
    c.changed()
}
fn scope(target: Target) -> Scope {
    Scope {
        workspace: target.workspace,
        environment: target.environment,
    }
}
impl Shell {
    pub fn save_panel_view(&mut self, l: &Layer, cx: &Cx) {
        if l.what == Sheet::Tool(Tool::Read) {
            self.remember_reading(l);
            return;
        }
        if self.portal.active {
            return;
        }
        if let Some(tool) = l.what.tool()
            && manageable(&l.what)
        {
            let key = (tool, scope(l.target));
            if self.portal.cached.len() >= 128 {
                self.portal.cached.clear();
                self.portal.query_memory.clear()
            }
            self.portal.cached.insert(key, l.scroll);
            if matches!(
                tool,
                Tool::Library | Tool::History | Tool::Bookmarks | Tool::Tabs
            ) {
                let q = self.text(Field::Query, cx);
                self.portal.query_memory.insert(key, q);
            }
        }
    }
    pub fn cached_query(&self, tool: Tool, target: Target) -> String {
        self.portal
            .query_memory
            .get(&(tool, scope(target)))
            .cloned()
            .unwrap_or_default()
    }
    pub fn present(&mut self, c: &Core, mut layer: Layer) {
        if self.center.mounting {
            layer.internal = true;
            layer.presentation = Page;
            layer.parent_row = false;
            if let Some(tool) = layer.what.tool() {
                layer.scroll = self
                    .portal
                    .cached
                    .get(&(tool, scope(layer.target)))
                    .copied()
                    .unwrap_or(0.)
            }
            self.stack.push(layer);
            self.using_dock = false;
            return;
        }
        if let Some(tool) = layer.what.tool() {
            if let Some(scroll) = self.portal.cached.get(&(tool, scope(layer.target))) {
                layer.scroll = *scroll
            }
            if self.portal.active {
                layer.presentation = Child;
            } else if self.dock.is_none()
                && self.surfaces.form.main()
                && self.surfaces.lens.is_none()
                && can_dock(&layer.what)
                && let Some(&side) = c.b.layout(self.ws).docks.get(&tool)
            {
                self.stack.clear();
                layer.parent_row = false;
                layer.presentation = Presentation::Side;
                self.using_dock = true;
                self.dock = Some((side, layer));
                return;
            }
        }
        self.stack.push(layer)
    }
    pub fn set_panel(
        &mut self,
        c: &mut Core,
        action: Intent,
        _r: Rect,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        if c.skin.saving() && matches!(action, Intent::Dock(_) | Intent::Undock) {
            return Err("布局正在保存，暂时不能修改停靠偏好".into());
        }
        let Some(visible) = self.pop() else {
            return Err("工具已收起".into());
        };
        if self.portal.active {
            match action {
                Intent::Panel(Op::Top) => {
                    let child = self.portal.child.as_mut().ok_or("面板已合回")?;
                    if !cfg!(feature = "qa") {
                        windows::top(w, !child.top)?
                    }
                    child.top = !child.top;
                }
                Intent::Panel(Op::Merge | Op::Hide) => {
                    if let Some(id) = self.portal.id() {
                        windows::save_placement(c, id, w)
                    }
                    self.merge_tool(w, cx, action == entry(Op::Hide));
                }
                _ => return Err("请先将工具合回原窗口".into()),
            }
            return Ok(());
        }
        if self.portal.pending.is_some() {
            return Err("正在将原面板移到独立窗口".into());
        }
        if self
            .focused(w, cx)
            .is_some_and(|f| self.edits.get(&f).is_some_and(|e| e.read(cx).composing()))
        {
            return Err("完成输入选词后可切换面板".into());
        }
        match action {
            Intent::Float => return self.detach_tool(c, w, cx),
            Intent::OpenAll => {
                if !manageable(&visible.what) {
                    return Err("此工具没有完整管理页".into());
                }
                let side = self
                    .stack
                    .is_empty()
                    .then(|| self.dock.as_ref().map(|x| x.0))
                    .flatten();
                let mut layer = if side.is_some() {
                    self.dock.take().unwrap().1
                } else {
                    self.stack.pop().ok_or("入口已收起")?
                };
                layer.return_to = Some((layer.presentation, side, layer.scroll));
                layer.presentation = Page;
                self.stack.push(layer);
                self.using_dock = false;
            }
            Intent::Panel(Op::Back) => {
                self.transfer_close(w, cx);
                self.clear_secrets(w, cx);
                self.leave_page()?;
            }
            Intent::Panel(Op::Hold) | Intent::Dock(_) => {
                if !can_dock(&visible.what) {
                    return Err("此工具只支持临时展开".into());
                }
                let hold = action == entry(Op::Hold);
                if !self.surfaces.form.main()
                    || self
                        .surfaces
                        .lens
                        .is_some_and(|l| l.dock.is_some() || l.tab == visible.target.tab)
                {
                    return Err("请先将查阅页转为标签或取消网页停靠".into());
                }
                let tool = visible.what.tool().unwrap();
                let target = visible.target;
                let from_dock = self.stack.is_empty();
                if !from_dock && self.dock.is_some() {
                    return Err("请先合上原面板，当前输入已保留".into());
                }
                let mut layer = if from_dock {
                    self.dock.take().ok_or("原面板已离开")?.1
                } else {
                    self.stack.pop().ok_or("菜单已收起")?
                };
                self.stack.clear();
                layer.parent_row = false;
                layer.return_to = None;
                let side = if let Intent::Dock(side) = action {
                    side
                } else {
                    layer.fallback.side(self.grid.screen)
                };
                layer.presentation = if hold { Held } else { Presentation::Side };
                self.dock = Some((side, layer));
                self.using_dock = true;
                if !hold && !c.b.private(target.tab) {
                    preference(c, self.ws, tool, Some(side))
                }
            }
            Intent::Undock => {
                let mut layer = self.dock.take().ok_or("原面板已收起")?.1;
                if let Some(tool) = layer.what.tool()
                    && layer.presentation == Presentation::Side
                {
                    preference(c, self.ws, tool, None)
                }
                layer.presentation = Near;
                layer.parent_row = false;
                if let Some(tool) = layer.what.tool() {
                    layer.anchor = Intent::Tool(tool)
                }
                layer.fallback = layer.resolve(&self.hits);
                self.stack.push(layer);
                self.using_dock = false
            }
            _ => return Err("面板已经变化".into()),
        }
        self.keyboard = None;
        self.hover = None;
        self.ui_dirty = true;
        c.repaint();
        Ok(())
    }
    pub fn leave_page(&mut self) -> Fallible {
        let mut layer = self.stack.pop().ok_or("管理页已经收起")?;
        if let Some((mode, side, scroll)) = layer.return_to.take() {
            layer.presentation = mode;
            layer.scroll = scroll;
            if let Some(side) = side {
                self.dock = Some((side, layer));
                self.using_dock = true;
                return Ok(());
            }
        } else {
            layer.presentation = Near
        }
        self.stack.push(layer);
        Ok(())
    }
    pub fn panel_headers(&self, c: &Core, layer: &Layer, model: &mut Panel) {
        if layer.what.tool().is_none() || !manageable(&layer.what) {
            return;
        }
        if matches!(
            layer.what.tool(),
            Some(Tool::Ai | Tool::Translate | Tool::Rules | Tool::Tasks)
        ) {
            return;
        }
        let t = layer.target;
        let origin = c.b.env(t.environment).map_or("已离开", |v| v.name.as_str());
        if model.badge.is_empty() {
            model.badge = origin.to_string()
        }
        if matches!(layer.presentation, Page | Presentation::Side | Held | Child) {
            let tab = c.b.resolve(t);
            let title = tab
                .as_ref()
                .map_or("原页面已变化，涉及网页的操作需要重新选择", |v| v.display());
            let row = crate::panel::Row::Label(
                format!("{origin}    ·    {title}"),
                if tab.is_ok() {
                    Tone::Subtle
                } else {
                    Tone::Warn
                },
            );
            model.rows.insert(0, row)
        }
    }
}
