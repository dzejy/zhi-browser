use super::*;

pub(super) fn rgb(value: &str) -> Fallible<u32> {
    let raw = value.trim();
    let raw = raw.strip_prefix('#').unwrap_or(raw);
    if raw.len() != 6 || !raw.bytes().all(|v| v.is_ascii_hexdigit()) {
        return Err("请填写六位颜色值，例如 #84CEFF".into());
    }
    u32::from_str_radix(raw, 16).map_err(|_| "颜色格式错误".into())
}
fn shift(keys: &mut [Tool], tool: Tool, delta: i8) -> Fallible {
    let index = keys
        .iter()
        .position(|k| *k == tool)
        .ok_or("请先把按键放到一条栏位上")?;
    let at = index
        .saturating_add_signed(delta as isize)
        .min(keys.len() - 1);
    if at == index {
        return Err("已经到达此栏的边缘".into());
    }
    keys.swap(index, at);
    Ok(())
}
pub(super) fn adjust(d: &mut Design, id: &Intent) -> Fallible<bool> {
    use Op::*;
    let l = &mut d.layout;
    let p = &mut d.look;
    match id {
        Intent::Customize(t, s, pin, hide) => {
            if matches!(t, Tool::Menu | Tool::Back | Tool::More) {
                return Err("菜单和后退保留入口".into());
            }
            l.place(*t, *s, *pin, *hide)
        }
        Intent::Pick(k) => match *k {
            Pick::Accent(i) if i < ACCENTS.len() => {
                p.accent = i;
                p.accent_rgb = None
            }
            Pick::Base(i) if i < BASES.len() => {
                p.base = i;
                p.base_rgb = None
            }
            Pick::Font(i) if i < FONTS.len() => p.font = i,
            Pick::Density(i) if i <= 2 => p.density = i,
            Pick::Glass(delta) => p.glass = p.glass.saturating_add_signed(delta).clamp(40, 200),
            Pick::Style => {
                p.style = if p.style == prefs::Style::Lumen {
                    prefs::Style::Elegant
                } else {
                    prefs::Style::Lumen
                }
            }
            _ => return Ok(false),
        },
        Intent::Flip(flag) => match flag {
            Flag::Dark => {
                p.dark = !p.dark;
                p.system = false
            }
            Flag::System => p.system = !p.system,
            Flag::Reduced => p.reduced = !p.reduced,
            Flag::Contrast => p.contrast = !p.contrast,
            Flag::Solid => p.solid = !p.solid,
            Flag::SnowPause => p.paused = !p.paused,
            Flag::SnowLevel => p.snow = (p.snow + 1) % 4,
            Flag::Banks => p.banks = (p.banks + 1) % 3,
            Flag::Bookmarks => l.bar = !l.bar,
            Flag::Vertical => l.vertical = !l.vertical,
            Flag::Independent => l.independent = !l.independent,
            Flag::RailSide => {
                l.sidebar = if l.sidebar == Side::Left {
                    Side::Right
                } else {
                    Side::Left
                }
            }
            Flag::Clock => l.show_clock = !l.show_clock,
            Flag::Links => l.show_links = !l.show_links,
            Flag::Immersive => {
                l.immersive = !l.immersive;
                l.hide_on_web = false;
            }
            Flag::HideOnWeb => {
                l.hide_on_web = !l.hide_on_web;
                l.immersive = false;
            }
            _ => return Ok(false),
        },
        Intent::Decor(op) => match *op {
            HomeLeft => l.home_left = !l.home_left,
            Style => {
                p.style = if p.style == prefs::Style::Lumen {
                    prefs::Style::Elegant
                } else {
                    prefs::Style::Lumen
                }
            }
            Background => p.wallpaper = None,
            Face(1, i) if i < FONTS.len() => p.note_font = i,
            Face(2, i) if i < CODE_FONTS.len() => p.code_font = i,
            Face(3, i) if i < FONTS.len() => p.reader_font = i,
            Dim(k, amount) => {
                let (v, min, max) = match k {
                    Knob::Rail => (&mut l.rail, 160, 500),
                    Knob::Bar => (&mut l.bar_height, 28, 52),
                    Knob::Tabs => (&mut l.tabs, 116, 460),
                    Knob::Address => (&mut l.address, 0, 2000),
                    Knob::Panels => (&mut l.dock_width, 312, 980),
                };
                *v = if amount == 0 {
                    min
                } else if k == Knob::Address && *v == 0 {
                    480
                } else {
                    v.saturating_add_signed(amount).clamp(min, max)
                };
            }
            Order(tool, delta) => {
                if l.left.contains(&tool) {
                    shift(&mut l.left, tool, delta)?
                } else if l.right.contains(&tool) {
                    shift(&mut l.right, tool, delta)?
                } else {
                    shift(&mut l.title, tool, delta)?
                }
            }
            Priority(tool) => {
                if !l.left.contains(&tool) && !l.right.contains(&tool) {
                    return Err("只给工具栏按键设置窄窗优先级".into());
                }
                if l.pinned.contains(&tool) {
                    l.pinned.retain(|t| *t != tool)
                } else {
                    l.pinned.insert(0, tool)
                }
            }
            RemoveDock(t) => {
                l.docks.remove(&t);
                l.dock_widths.remove(&t);
            }
            Top(tool) => {
                if matches!(tool, Tool::Menu | Tool::Back | Tool::More) {
                    return Err("菜单和后退保留入口".into());
                }
                l.place(tool, None, false, false);
                l.more.retain(|v| *v != tool);
                l.title.push(tool)
            }
            Reset => *p = Look::default(),
            _ => return Ok(false),
        },
        _ => return Ok(false),
    }
    Ok(true)
}
fn related(id: &Intent) -> bool {
    matches!(
        id,
        Intent::Decor(_)
            | Intent::Customize(..)
            | Intent::Flip(
                Flag::Dark
                    | Flag::System
                    | Flag::Reduced
                    | Flag::Contrast
                    | Flag::Solid
                    | Flag::SnowPause
                    | Flag::SnowLevel
                    | Flag::Banks
                    | Flag::Bookmarks
                    | Flag::Vertical
                    | Flag::Independent
                    | Flag::RailSide
                    | Flag::Clock
                    | Flag::Links
                    | Flag::Immersive
                    | Flag::HideOnWeb
            )
            | Intent::Pick(
                Pick::Accent(_)
                    | Pick::Base(_)
                    | Pick::Font(_)
                    | Pick::Density(_)
                    | Pick::Glass(_)
                    | Pick::Style
                    | Pick::Layout(_)
            )
    )
}
impl Shell {
    pub fn design_open(
        &mut self,
        c: &Core,
        ws: Id,
        layer: &Layer,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible<Option<Field>> {
        if self
            .workshop
            .draft
            .as_ref()
            .is_some_and(|d| d.base.ws != ws)
        {
            return Err("另一工作区还有一份外观预览。请先回到原工作区保存或取消".into());
        }
        if self.workshop.draft.is_none() {
            let state = State::read(&c.b, ws)?;
            self.workshop.draft = Some(Edit::new(state));
        }
        let d = self.workshop.draft.as_ref().unwrap();
        let current = &d.trial.look;
        let field = match layer.what {
            Sheet::Decor(Section::Color) => {
                let base = current.base();
                let accent = current.accent();
                self.set(Field::Theme(1), format!("#{base:06X}"), w, cx);
                self.set(Field::Theme(2), format!("#{accent:06X}"), w, cx);
                Some(Field::Theme(1))
            }
            Sheet::Decor(Section::Profile) => {
                let name = d.trial.layout.name.clone();
                self.set(Field::Theme(0), name, w, cx);
                None
            }
            Sheet::Decor(Section::New) => {
                let name = format!("{} 副本", d.trial.layout.name);
                self.set(Field::Theme(6), name, w, cx);
                Some(Field::Theme(6))
            }
            Sheet::Decor(Section::Keys) => {
                self.set(Field::Theme(5), "", w, cx);
                Some(Field::Theme(5))
            }
            _ => None,
        };
        Ok(field)
    }
    pub(super) fn discard_design(&mut self, c: &mut Core) {
        self.workshop.draft = None;
        self.workshop.picker = None;
        self.workshop.job = None;
        if let Some(p) = self.workshop.photo.take() {
            c.skin.images.retire(p.image)
        }
        self.edits.retain(|f, _| !matches!(f, Field::Theme(_)));
    }
    pub fn design_idle(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.surfaces.form.main() || self.surfaces.little() {
            let owner = self.shared.clone();
            let mut c = owner.borrow_mut();
            if !self.previewing()
                && self.workshop.receipt.is_none()
                && self.workshop.picker.is_none()
                && self.workshop.job.is_none()
                && self
                    .workshop
                    .draft
                    .as_ref()
                    .is_some_and(|d| !d.touched() || d.error.is_empty())
            {
                self.discard_design(&mut c)
            }
            let current = c.b.look(self.ws);
            let active = self
                .workshop
                .draft
                .as_ref()
                .filter(|d| self.previewing() && d.preview);
            let key = active.map_or(current.wallpaper, |d| d.trial.look.wallpaper.clone());
            if key.as_ref().is_none_or(|k| {
                self.workshop
                    .photo
                    .as_ref()
                    .is_none_or(|v| v.stored.key != *k)
            }) {
                c.prepare_picture(key, w, cx)
            } else {
                c.prepare_picture(None, w, cx)
            }
        }
        let Some(task) = &self.workshop.job else {
            return;
        };
        let outcome = match task.rx.try_recv() {
            Ok(v) => v,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => Err("处理文件的任务已停止。原布局已保留".into()),
        };
        let ws = task.ws;
        self.workshop.job = None;
        let Some(d) = self.workshop.draft.as_mut().filter(|d| d.base.ws == ws) else {
            return;
        };
        let prior = (d.trial.clone(), d.goal.clone());
        match outcome {
            Ok(Prepared::Photo(photo)) => {
                d.trial.look.wallpaper = Some(photo.contents.key.clone());
                let staged = Preview {
                    stored: photo.contents,
                    image: Rc::new(photo.surface),
                };
                if let Some(earlier) = self.workshop.photo.replace(staged) {
                    self.shared.borrow_mut().skin.images.retire(earlier.image)
                }
                d.revise(prior);
                d.label = "图片只在本窗口预览，保存后生效".into()
            }
            Ok(Prepared::Layout(plan)) => {
                d.trial = *plan;
                d.revise(prior);
                d.label = "已导入本机布局预览，未替换现有配置".into()
            }
            Ok(Prepared::Export(path)) => {
                d.label = format!("副本已导出至 {}", path.display());
                d.error.clear()
            }
            Err(error) => d.error = error,
        }
        self.ui_dirty = true;
        cx.notify()
    }
    fn prepare_design(
        &mut self,
        c: &Core,
        job: impl FnOnce() -> Fallible<Prepared> + Send + 'static,
    ) -> Fallible {
        if self.workshop.job.is_some() {
            return Err("正在处理上一份文件".into());
        }
        let ws = self.workshop.draft.as_ref().ok_or("原预览已关闭")?.base.ws;
        let (tx, rx) = mpsc::sync_channel(1);
        self.workshop.job = Some(Task { rx, ws });
        c.tasks.spawn_blocking(move || {
            let _ = tx.send(job());
        });
        Ok(())
    }
    fn browse_design(
        &mut self,
        c: &mut Core,
        image: bool,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        if self.workshop.picker.is_some() {
            return Err("已有一个打开对话框".into());
        }
        let token = c.ticket();
        self.workshop.picker = Some(token);
        let surface = w.window_handle();
        let rx = cx.prompt_for_paths(g::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(
                if image {
                    "选择本机壁纸"
                } else {
                    "选择布局"
                }
                .into(),
            ),
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = rx.await;
            let _ = surface.update(cx, |_, w, cx| {
                this.update(cx, |s, cx| {
                    if s.workshop.picker != Some(token) {
                        return;
                    }
                    s.workshop.picker = None;
                    if !s.previewing() {
                        return;
                    }
                    match result {
                        Ok(Ok(Some(paths))) => {
                            if let Some(path) = paths.first() {
                                s.set(
                                    Field::Theme(if image { 3 } else { 4 }),
                                    path.to_string_lossy(),
                                    w,
                                    cx,
                                );
                                s.run(entry(Op::Load(image)), s.fallback(), 2, w, cx)
                            }
                        }
                        Ok(Ok(None)) => {}
                        _ => s.say("文件选择器未能打开，可输入完整的本地路径"),
                    }
                    cx.notify()
                })
            });
        })
        .detach();
        Ok(())
    }
    pub fn theme_offer(
        &mut self,
        c: &mut Core,
        title: String,
        base: Option<u32>,
        accent: Option<u32>,
        background: Option<Vec<u8>>,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        if base.into_iter().chain(accent).any(|v| v > 0xffffff) {
            return Err("主题颜色无效".into());
        }
        if self.workshop.receipt.is_some() || self.workshop.job.is_some() {
            return Err("请等候上一份外观操作".into());
        }
        self.show(
            c,
            Sheet::Tool(Tool::Theme),
            Intent::Tool(Tool::Theme),
            self.fallback(),
            2,
            w,
            cx,
        )?;
        let edit = self.workshop.draft.as_mut().ok_or("无法创建主题预览")?;
        let prior = (edit.trial.clone(), edit.goal.clone());
        if let Some(v) = base {
            edit.trial.look.base_rgb = Some(v)
        }
        if let Some(v) = accent {
            edit.trial.look.accent_rgb = Some(v)
        }
        edit.label = format!("来自「{title}」的配色预览。保存前可切换炫雅检查效果。");
        edit.revise(prior);
        if let Some(bytes) = background {
            self.prepare_design(c, move || files::wallpaper(bytes).map(Prepared::Photo))?
        }
        Ok(())
    }
    fn save_design(&mut self, c: &mut Core, change: Change, reverse: bool) -> Fallible {
        let image =
            self.workshop
                .photo
                .as_ref()
                .filter(|photo| {
                    let wanted = Some(&photo.stored.key);
                    let state = &change.after;
                    state.global.wallpaper.as_ref() == wanted
                        || state.personal.iter().chain(&state.local).any(|l| {
                            l.variant.as_ref().and_then(|v| v.wallpaper.as_ref()) == wanted
                        })
                })
                .cloned();
        self.workshop.receipt = Some(c.request_design(self.id, change, reverse, image)?);
        Ok(())
    }
    pub fn design_action(
        &mut self,
        c: &mut Core,
        id: &Intent,
        r: Rect,
        d: u8,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Option<Fallible> {
        if !related(id) {
            return None;
        }
        let result = self.design_run(c, id, r, d, w, cx);
        if let Err(message) = &result
            && let Some(draft) = &mut self.workshop.draft
        {
            draft.error = message.clone()
        }
        Some(result)
    }
    fn design_run(
        &mut self,
        c: &mut Core,
        id: &Intent,
        r: Rect,
        d: u8,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        use Op::*;
        if self.portal.active || self.finder.window || self.pinned_image() {
            return Err("请在主窗口修改外观".into());
        }
        if self.workshop.receipt.is_some() {
            return Err("正在写入布局，请等候回执".into());
        }
        let editor = self.previewing();
        if !editor {
            // Instant shortcuts use the same validators and receipt as previews.
            let state = State::read(&c.b, self.ws)?;
            let mut edit = Edit::new(state.clone());
            if !adjust(&mut edit.trial, id)? {
                return Err("请先打开主题或布局编辑".into());
            }
            let delta = edit.change(&state)?;
            return self.save_design(c, delta, false);
        }
        if self.workshop.job.is_some() && !matches!(id, Intent::Decor(CancelPending | Discard)) {
            return Err("正在读取或导出文件，可以取消等待".into());
        }
        let draft = self.workshop.draft.as_mut().unwrap();
        let prior = (draft.trial.clone(), draft.goal.clone());
        if adjust(&mut draft.trial, id)? {
            draft.revise(prior);
            if matches!(id, Intent::Decor(Reset)) {
                self.stack.pop();
            }
            return Ok(());
        }
        let op = match *id {
            Intent::Decor(a) => a,
            Intent::Pick(Pick::Layout(i)) => Trial(i),
            _ => return Err("设置项不在允许范围".into()),
        };
        match op {
            Area(section) => return self.show(c, Sheet::Decor(section), id.clone(), r, d, w, cx),
            Preview => draft.preview = !draft.preview,
            CancelPending => {
                self.workshop.job = None;
                draft.label = "已停止等候。现有预览未变。已开始写入的文件可能会继续完成。".into()
            }
            Destination(which) => {
                draft.goal = if which == super::Destination::Personal {
                    Goal::Personal
                } else {
                    Goal::Workspace
                }
            }
            Follow => {
                draft.goal = Goal::Follow;
                draft.trial = Design::from(draft.base.profile(), &draft.base.global)
            }
            Trial(index) => {
                let profile = draft
                    .base
                    .personal
                    .get(index)
                    .ok_or("布局已变化，请重新打开")?;
                draft.trial = Design::from(profile, &draft.base.global);
                draft.goal = Goal::Switch(index)
            }
            Previous => {
                let (plan, goal) = draft.past.pop().ok_or("没有更早的预览")?;
                draft.future.push(prior);
                draft.trial = plan;
                draft.goal = goal;
                draft.preview = true;
                draft.error.clear();
                return Ok(());
            }
            Redo => {
                let (plan, goal) = draft.future.pop().ok_or("没有可重做的预览")?;
                draft.past.push(prior);
                draft.trial = plan;
                draft.goal = goal;
                draft.preview = true;
                draft.error.clear();
                return Ok(());
            }
            Discard => {
                self.discard_design(c);
                while self.stack.last().is_some_and(|v| is_editor(&v.what)) {
                    self.stack.pop();
                }
                self.for_shell(w, cx);
                self.say("预览已取消，配置未改变");
                return Ok(());
            }
            Restore => {
                let state = State::read(&c.b, self.ws)?;
                self.discard_design(c);
                self.workshop.draft = Some(Edit::new(state));
                return Ok(());
            }
            DropLook => draft.trial.look = draft.base.global.clone(),
            Commit | SaveAs | Delete(_) | Undo => {
                if op == SaveAs {
                    let name = self.text(Field::Theme(6), cx).trim().to_string();
                    self.workshop.draft.as_mut().unwrap().goal = Goal::Copy(name)
                }
                if let Delete(index) = op {
                    if self
                        .pop()
                        .is_none_or(|l| l.what != Sheet::Decor(Section::Remove(index)))
                    {
                        return Err("移除对象已改变".into());
                    }
                    self.workshop.draft.as_mut().unwrap().goal = Goal::Remove(index)
                }
                let edit = self.workshop.draft.as_ref().unwrap();
                let state = State::read(&c.b, edit.base.ws)?;
                let delta = if op == Undo {
                    if edit.touched() {
                        return Err("先保存或取消当前预览，再撤销此前的更改".into());
                    }
                    c.skin
                        .last(state.ws)
                        .ok_or("没有可以撤销的上一次调整")?
                        .reverse()
                        .rebase(&state)?
                } else {
                    edit.change(&state)?
                };
                return self.save_design(c, delta, op == Undo);
            }
            Review => {
                draft.error.clear();
                draft.preview = true
            }
            Browse(image) => return self.browse_design(c, image, w, cx),
            Load(image) => {
                let path = PathBuf::from(
                    self.text(Field::Theme(if image { 3 } else { 4 }), cx)
                        .trim(),
                );
                return self.prepare_design(c, move || {
                    if image {
                        files::file(&path).map(Prepared::Photo)
                    } else {
                        files::import(&path).map(Box::new).map(Prepared::Layout)
                    }
                });
            }
            Export => {
                let plan = draft.trial.clone();
                let root = c.root.clone();
                return self
                    .prepare_design(c, move || files::export(&root, plan).map(Prepared::Export));
            }
            Reload => {
                if let Some(key) = &draft.trial.look.wallpaper {
                    c.skin.images.errors.remove(key);
                }
            }
            Rename => {
                let name = self.text(Field::Theme(0), cx).trim().to_owned();
                if name.is_empty() || name.chars().count() > 36 {
                    return Err("请填写 1 至 36 字布局名称".into());
                }
                let draft = self.workshop.draft.as_mut().unwrap();
                draft.trial.layout.name = name;
                draft.revise(prior);
                return Ok(());
            }
            SetColor => {
                let base = rgb(&self.text(Field::Theme(1), cx))?;
                let accent = rgb(&self.text(Field::Theme(2), cx))?;
                let draft = self.workshop.draft.as_mut().unwrap();
                draft.trial.look.base_rgb = Some(base);
                draft.trial.look.accent_rgb = Some(accent);
                draft.revise(prior);
                self.stack.pop();
                return Ok(());
            }
            _ => return Err("请重新选择设置".into()),
        }
        draft.revise(prior);
        Ok(())
    }
}
