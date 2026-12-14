use super::*;
impl Shell {
    pub fn search_active(&self) -> bool {
        self.finder.window
            || self
                .stack
                .last()
                .is_some_and(|v| v.what == Sheet::Tool(Tool::Command))
    }
    pub fn begin_search(&mut self, c: &Core, target: Target, w: &mut Window, cx: &mut Cx) {
        self.finder.clear();
        self.set(Field::Finder, "", w, cx);
        self.finder.change(c, Field::Finder, target, String::new());
    }
    pub fn keep_address(&mut self, c: &Core, id: Id, value: String) {
        if value.is_empty() || !c.b.tab(id).is_some_and(|_| !c.b.private(id)) {
            return;
        }
        self.nav_memory.insert(id, value);
    }
    pub fn search_idle(&mut self, w: &mut Window, cx: &mut Cx) {
        let full = self.search_active();
        let focus = self.focused(w, cx);
        let shared = self.shared.clone();
        if full {
            if self
                .edits
                .get(&Field::Finder)
                .is_some_and(|e| e.read(cx).composing())
            {
                self.finder.cancel();
                return;
            }
            let value = self.text(Field::Finder, cx);
            let mut c = shared.borrow_mut();
            let target = if self.finder.window {
                self.finder.target
            } else {
                self.stack.last().map(|v| v.target)
            };
            let Some(t) = target else { return };
            if self.finder.query != value
                || self.finder.field != Some(Field::Finder)
                || self.finder.target != target
                || self.finder.catalog != catalog::stamp(&c.b, t.workspace)
            {
                self.finder.change(&c, Field::Finder, t, value);
                cx.notify()
            }
            if let Err(e) = self.finder.begin_query(&mut c, self.id) {
                self.finder.error = e;
                cx.notify()
            }
            return;
        }
        if self.finder.field == Some(Field::Finder)
            && !self
                .stack
                .iter()
                .any(|v| v.what == Sheet::Tool(Tool::Command))
        {
            self.finder.clear()
        }
        let Some(f) = focus.filter(|v| {
            matches!(
                v,
                Field::Address | Field::Search | Field::Home | Field::Lens
            )
        }) else {
            if self.finder.inline_field().is_some() && self.pressed.is_none() {
                self.finder.clear();
                cx.notify()
            }
            return;
        };
        if self.edits.get(&f).is_some_and(|v| v.read(cx).composing()) || !self.stack.is_empty() {
            if self.finder.inline_field().is_some() {
                self.finder.clear();
                cx.notify()
            }
            return;
        }
        let input = self.text(f, cx);
        let mut c = shared.borrow_mut();
        let Some(t) = self.context_tab(&c.b) else {
            return;
        };
        let target = t.target();
        let real = f == Field::Address
            && (self
                .addr
                .as_ref()
                .is_none_or(|(id, original)| *id != t.id || *original == input))
            || f == Field::Lens && t.url == input;
        if !c.b.prefs.lookup.suggest
            || real
            || input.trim().is_empty()
            || self
                .finder
                .dismissed
                .as_ref()
                .is_some_and(|(field, prior)| *field == f && input == *prior)
        {
            if self.finder.inline_field().is_some() {
                self.finder.clear();
                cx.notify()
            }
            return;
        }
        self.finder.dismissed = None;
        if self.finder.query != input
            || self.finder.field != Some(f)
            || self.finder.target != Some(target)
            || self.finder.catalog != catalog::stamp(&c.b, target.workspace)
        {
            self.finder.change(&c, f, target, input);
            cx.notify()
        }
        if self.finder.poll_online(&c) {
            cx.notify()
        }
        if let Err(err) = self.finder.begin_query(&mut c, self.id) {
            self.finder.error = err;
            cx.notify()
        }
    }
    pub fn hide_inline(&mut self) -> bool {
        if let Some(field) = self.finder.inline_field() {
            self.finder.dismissed = Some((field, self.finder.query.clone()));
            self.finder.clear();
            true
        } else {
            false
        }
    }
    pub fn search_key(
        &mut self,
        key: &str,
        ctrl: bool,
        shift: bool,
        alt: bool,
        repeat: bool,
        w: &mut Window,
        cx: &mut Cx,
    ) -> bool {
        if self.finder.window && key == "escape" {
            self.run(intent(Op::Close), self.fallback(), 0, w, cx);
            return true;
        }
        if key == "escape" && !ctrl && !alt && self.hide_inline() {
            cx.notify();
            return true;
        }
        let full = self.search_active();
        if !full && self.finder.inline_field().is_none() {
            return false;
        }
        if !ctrl && !alt && matches!(key, "up" | "down") {
            self.search_idle(w, cx);
            self.finder.arrow(key == "down");
            cx.notify();
            return true;
        }
        if full && key == "enter" && ctrl && !alt {
            if !repeat {
                let command = if shift {
                    intent(Op::Choose(self.finder.serial, Key::Ask))
                } else {
                    intent(Op::QueryEngine(self.shared.borrow().b.engine(self.ws).0))
                };
                self.run(command, self.fallback(), 2, w, cx)
            }
            return true;
        }
        if full && alt && !ctrl && matches!(key, "1" | "2" | "3" | "4") {
            self.finder.way = Some(match key {
                "1" => Way::Tab,
                "2" => Way::Peek,
                "3" => Way::Little,
                _ => Way::Web,
            });
            cx.notify();
            return true;
        }
        if key == "enter"
            && !ctrl
            && !alt
            && (full
                || self.finder.selected.is_some()
                || shift
                || query::Parsed::new(&self.finder.query).local())
        {
            if !repeat {
                self.search_idle(w, cx);
                self.run(
                    intent(Op::SearchHere(shift)),
                    self.fallback(),
                    if full { 2 } else { 0 },
                    w,
                    cx,
                )
            }
            return true;
        }
        if self.finder.window && ctrl && key == "w" {
            self.run(intent(Op::Close), self.fallback(), 0, w, cx);
            return true;
        }
        // Search is a read-only command surface. Do not let browser shortcuts
        // silently act on a background page or forge a second active window.
        if self.finder.window {
            return (ctrl || alt)
                && !matches!(
                    key,
                    "a" | "c"
                        | "x"
                        | "v"
                        | "z"
                        | "y"
                        | "left"
                        | "right"
                        | "backspace"
                        | "delete"
                        | "home"
                        | "end"
                );
        }
        false
    }
    pub fn search_action(
        &mut self,
        c: &mut Core,
        op: Op,
        r: Rect,
        d: u8,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        match op {
            Op::Catalog(task) => return self.catalog_action(c, task, w, cx),
            Op::Settings => return self.show(c, Sheet::SearchPreferences, intent(op), r, d, w, cx),
            Op::Forget => {
                let s = scope(self.visible_layer().ok_or("面板已关闭")?.target);
                self.finder.orphan.retain(|(_, from, _)| *from != s);
                return Ok(());
            }
            Op::New | Op::Restore(_) => {
                let value = if let Op::Restore(i) = op {
                    let s = self.context_tab(&c.b).ok_or("标签已关闭")?.scope();
                    self.finder
                        .orphan
                        .iter()
                        .find(|(key, from, _)| *key == i && *from == s && !c.b.scope_private(s))
                        .map(|v| v.2.clone())
                        .ok_or("草稿已移除或身份已变化")?
                } else {
                    String::new()
                };
                self.show(c, Sheet::Tool(Tool::Command), intent(Op::New), r, 0, w, cx)?;
                self.finder.only_new = matches!(op, Op::New);
                self.set(Field::Finder, value, w, cx);
                self.finder.rebuild(c);
                return Ok(());
            }
            Op::Toggle(_) | Op::SetWay(..) => {
                let before = c.b.prefs.lookup.clone();
                if self
                    .visible_layer()
                    .is_none_or(|l| c.b.private(l.target.tab))
                {
                    return Err("请在普通工作区修改搜索偏好".into());
                }
                return c.configure(
                    self.id,
                    crate::configuration::Receipt {
                        label: "已保存搜索偏好",
                        ..Default::default()
                    },
                    move |b| {
                        let prefs = &mut b.prefs.lookup;
                        if prefs != &before {
                            return Err("搜索设置发生了变化".into());
                        }
                        match op {
                            Op::Toggle(k) => {
                                let value = match k {
                                    0 => &mut prefs.suggest,
                                    1 => &mut prefs.tabs,
                                    2 => &mut prefs.closed,
                                    3 => &mut prefs.history,
                                    4 => &mut prefs.bookmarks,
                                    5 => &mut prefs.notes,
                                    6 => &mut prefs.text,
                                    7 => &mut prefs.downloads,
                                    8 => &mut prefs.commands,
                                    9 => &mut prefs.other,
                                    _ => return Err("此来源已失效".into()),
                                };
                                *value = !*value;
                            }
                            Op::SetWay(desktop, way) => {
                                if desktop {
                                    prefs.desktop = way
                                } else {
                                    prefs.default = way
                                }
                            }
                            _ => unreachable!(),
                        }
                        Ok(())
                    },
                );
            }
            Op::Mode(way) => {
                self.finder.way = Some(way);
                self.finder.rebuild(c);
                self.focus_field(Field::Finder, false, w, cx);
                return Ok(());
            }
            Op::Close => {
                if self.finder.window {
                    return self.close_search(c, true, w, cx);
                }
                self.finder.clear();
                self.stack.pop();
                self.for_shell(w, cx);
                self.to_page = self.context_tab(&c.b).map(|t| t.id);
                return Ok(());
            }
            _ => {}
        }
        let field = self.finder.field.ok_or("先重新输入内容")?;
        let value = self.text(field, cx);
        if let Some(t) = self.finder.target
            && self.finder.query != value
        {
            self.finder.change(c, field, t, value);
            if matches!(op, Op::Choose(..)) {
                return Err("输入已经变化，请重新选择".into());
            }
        }
        let parts = match op {
            Op::Choose(serial, key) => {
                if serial != self.finder.serial
                    || key != Key::Ask && !self.finder.items.iter().any(|i| i.key == key)
                {
                    return Err("本机结果已更新，请再选一次".into());
                }
                let way = if self.mods.shift {
                    Way::Little
                } else {
                    self.finder.way.unwrap_or(Way::Tab)
                };
                Submission {
                    catalog: self.finder.catalog,
                    source: self.finder.target.ok_or("来源页已关闭")?,
                    field,
                    key,
                    query: self.finder.query.clone(),
                    way,
                }
            }
            Op::QueryEngine(index) => Submission {
                catalog: self.finder.catalog,
                source: self.finder.target.ok_or("原页面已关闭")?,
                field,
                key: Key::Web(index),
                query: self.finder.query.clone(),
                way: self.finder.way.unwrap_or(Way::Tab),
            },
            Op::SearchHere(shift) => self.finder.submit(shift)?,
            _ => return Err("此选项已经变化".into()),
        };
        if self.finder.window {
            return self.give_search(c, parts, w);
        }
        self.apply_item(c, parts, r, w, cx)
    }
    pub fn apply_item(
        &mut self,
        c: &mut Core,
        parts: Submission,
        r: Rect,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let Submission {
            source,
            field,
            key,
            way,
            query,
            catalog,
        } = parts;
        if catalog != catalog::stamp(&c.b, source.workspace) {
            return Err("引擎或快捷词已经变化，请重新核对".into());
        }
        let t = c.b.resolve(source)?;
        if !self.permits_target(c, source)
            || self.context_tab(&c.b).map(Tab::target) != Some(source)
        {
            return Err("原页面已经变化，草稿仍在。请返回原标签后重试".into());
        }
        let private = c.b.private(t.id);
        let options = &c.b.prefs.lookup;
        let allowed =
            |v: &Tab| v.scope() == t.scope() || !private && !c.b.private(v.id) && options.other;
        let mut durable = false;
        let mut web = None;
        let mut action = None;
        match key {
            Key::Local => return Err("仅查找了本机内容，保留原输入".into()),
            Key::Suggested(i) => {
                let term = self.finder.online_term(c, i)?;
                web = Some(navigation::search(c.b.engine(source.workspace).2, &term)?)
            }
            Key::Organize => {
                if !options.commands {
                    return Err("命令来源已关闭".into());
                }
                action = Some(Intent::Show(Sheet::Collections(
                    crate::spaces::TabSection::Today,
                )))
            }
            Key::Research => {
                if private || !options.commands {
                    return Err("请在普通窗口启用命令来源".into());
                }
                if self.portal.separate(Tool::Ai) {
                    return Err("请先合回独立的研究窗口".into());
                }
                let mut ids =
                    c.b.in_space(source.workspace)
                        .filter(|t| c.b.selected.contains(&t.id))
                        .map(|t| t.id)
                        .collect::<Vec<_>>();
                if ids.is_empty() {
                    ids = c.b.space(source.workspace).unwrap().split.clone()
                }
                let anchor = self.anchor(&Intent::Tool(Tool::Ai));
                self.stack.clear();
                self.show(
                    c,
                    Sheet::Tool(Tool::Ai),
                    Intent::Tool(Tool::Ai),
                    anchor,
                    0,
                    w,
                    cx,
                )?;
                self.lab_comparison(c, source, &ids, w, cx)?
            }
            Key::Web(i) => {
                let (index, _, url) = c.b.engine(source.workspace);
                if i != index {
                    return Err("当前引擎已更新，请再次选择".into());
                }
                if query::Parsed::new(&query).local() {
                    return Err("当前限定为本机资料。先移除范围前缀再搜索网页".into());
                }
                web = Some(navigation::search(url, &query)?)
            }
            Key::Url => {
                if query.trim().is_empty() {
                    return Err("请先输入网址或关键词".into());
                }
                web = Some(classify(&c.b, source.workspace, Some(field), &query)?)
            }
            Key::Tab(id) => {
                let t =
                    c.b.tab(id)
                        .filter(|t| options.tabs && t.transient.is_none() && allowed(t))
                        .ok_or("该标签已关闭或不在授权范围")?;
                if way == Way::Little
                    && self.mods.shift
                    && t.scope() == scope(source)
                    && !t.act.dirty
                    && t.durable()
                    && !t.internal()
                {
                    web = Some(t.url.clone())
                } else {
                    action = Some(Intent::SpaceOp(SpaceOp::Group(GroupOp::Jump(id))))
                }
            }
            Key::Closed(id) => {
                if private
                    || !options.closed
                    || !c
                        .b
                        .closed
                        .iter()
                        .any(|v| v.id == id && v.scope() == scope(source))
                {
                    return Err("原标签已恢复或已移除".into());
                }
                action = Some(Intent::SpaceOp(SpaceOp::Group(GroupOp::Reopen(id))))
            }
            Key::Record(id, version) => {
                if private {
                    return Err("无痕窗口不能读取普通资料".into());
                }
                let row = self
                    .finder
                    .records
                    .iter()
                    .find(|v| {
                        v.id == id
                            && v.version == version
                            && v.scope == scope(source)
                            && options.include(v.kind)
                    })
                    .ok_or("原资料已变更，请重新选择")?;
                if !private
                    && matches!(row.kind, Kind::History | Kind::Bookmark)
                    && !row.url.is_empty()
                {
                    web = Some(row.url.clone());
                    durable = true
                } else {
                    action = Some(Intent::Show(Sheet::Record(id)))
                }
            }
            Key::Ask => {
                if private || query.trim().is_empty() {
                    return Err("请先在普通窗口输入问题".into());
                }
                if query::Parsed::new(&query).local() {
                    return Err("先移除本机资料前缀再写入 AI 草稿".into());
                }
                if self.portal.separate(Tool::Ai) {
                    self.portal.route_question(source, query)?;
                    self.stack.clear();
                    self.finder.clear();
                    self.say("已交给原页面的独立研究窗口");
                    return Ok(());
                }
                let anchor = self.anchor(&Intent::Tool(Tool::Ai));
                self.stack.clear();
                self.show(
                    c,
                    Sheet::Tool(Tool::Ai),
                    Intent::Tool(Tool::Ai),
                    anchor,
                    0,
                    w,
                    cx,
                )?;
                self.lab_append_question(c, source, query, w, cx)?
            }
            Key::Space(id) => {
                if private
                    || !options.commands
                    || c.b
                        .space(id)
                        .is_none_or(|s| c.b.env(s.environment).is_none_or(|e| e.private))
                {
                    return Err("该工作区已关闭或不可访问".into());
                }
                if !options.other
                    && c.b
                        .space(id)
                        .is_none_or(|s| s.environment != source.environment)
                {
                    return Err("请先允许切换其他身份".into());
                }
                action = Some(Intent::Switch(id))
            }
            Key::Command(index) => {
                if !options.commands {
                    return Err("命令来源已关闭".into());
                }
                let id = CATALOG.get(index).ok_or("命令已移除")?.0;
                action = Some(if query::caution(id) {
                    Intent::Show(Sheet::Global(index))
                } else {
                    self.command_for(c, id)?
                })
            }
            Key::Tool(k) => {
                if !options.commands {
                    return Err("命令来源已关闭".into());
                }
                action = Some(
                    query::as_command(k)
                        .map_or(Intent::Tool(k), |n| Intent::Show(Sheet::Global(n))),
                )
            }
            Key::Folder(_) => return Err("分组不存在".into()),
        }
        if let Some(url) = web {
            let url = navigation::validate(&url)?;
            if durable && !persistable_url(&url) {
                return Err("请先在资料内核对原网址".into());
            }
            let inline = matches!(
                field,
                Field::Address | Field::Home | Field::Search | Field::Lens
            );
            if way == Way::Tab && inline || url.starts_with("zhi:") {
                if self.lens_focus(source.tab) && url.starts_with("zhi:") {
                    return Err("请先转为标签再打开内部页面".into());
                }
                let new = !inline || self.mods.alt || c.b.resolve(source)?.act.dirty;
                if field == Field::Lens && !new {
                    c.navigate(source.tab, &url)?;
                    self.for_shell(w, cx)
                } else {
                    self.execute(c, Intent::Navigate(url, new), r, 0, w, cx)?;
                }
                if field != Field::Address {
                    self.set(field, "", w, cx)
                }
            } else {
                self.begin_reading(c, source, &url, way, r, w, cx)?;
            }
        }
        if let Some(action) = action {
            self.mods = g::Modifiers::default();
            self.stack.clear();
            let here = self.anchor(&action);
            self.execute(c, action, here, 0, w, cx)?;
        }
        self.finder.clear();
        Ok(())
    }
}
