use super::*;

fn choose(field: u8, owner: isize) -> Fallible<Option<String>> {
    use windows_sys::Win32::UI::Controls::Dialogs::*;
    let filter = match field {
        7 => "域名规则\0*.txt;*.list;*.hosts\0所有文件\0*.*\0\0",
        8 => "本机扩展或主题清单、CRX\0manifest.json;*.crx\0\0",
        4 => "本机脚本、样式\0*.js;*.css\0\0",
        _ => return Err("文件类型不支持".into()),
    }
    .encode_utf16()
    .collect::<Vec<_>>();
    let mut buf = vec![0u16; 32768];
    let mut options = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner as _,
        lpstrFilter: filter.as_ptr(),
        lpstrFile: buf.as_mut_ptr(),
        nMaxFile: buf.len() as _,
        Flags: OFN_NOCHANGEDIR
            | OFN_DONTADDTORECENT
            | OFN_FILEMUSTEXIST
            | OFN_PATHMUSTEXIST
            | OFN_HIDEREADONLY,
        ..Default::default()
    };
    // The modal common dialog owns no Rust references and cannot launch a file.
    if unsafe { GetOpenFileNameW(&mut options) } == 0 {
        return if unsafe { CommDlgExtendedError() } == 0 {
            Ok(None)
        } else {
            Err("无法打开文件选择器，可填写本机路径".into())
        };
    }
    let len = buf.iter().position(|&s| s == 0).ok_or("文件名太长")?;
    Ok(Some(
        String::from_utf16(&buf[..len]).map_err(|_| "文件名编码有误")?,
    ))
}

enum ReadResult {
    Path(Option<String>),
    Selection(rules::Selection),
    Filter(Filter),
}

impl Shell {
    // No file access or modal dialog may run while Core is borrowed by a
    // GPUI input callback. Keep the original layer, editor state and target.
    #[allow(clippy::too_many_arguments)]
    fn read_site_file(
        &mut self,
        c: &mut Core,
        t: Target,
        tool: Tool,
        f: &Frame,
        task: Task,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        if self.site_ui.io.is_some() {
            return Err("正在读取上一项，请稍候".into());
        }
        let field = match task {
            Task::Choose(field @ (4 | 7 | 8)) => field,
            Task::ReadFilter => 7,
            Task::Import if tool == Tool::Extensions => 8,
            Task::Import => 4,
            _ => return Err("不支持的文件操作".into()),
        };
        let file = self.text(Field::Site(field), cx);
        let previous = rules::digest(file.as_bytes());
        let original = [0, 6].map(|i| rules::digest(self.text(Field::Site(i), cx).as_bytes()));
        let owner = crate::shell::hwnd(w);
        let key = (c.ticket(), t, tool);
        let epoch = self.site_ui.epoch;
        let view = f.view;
        let replacing = f.updating;
        self.site_ui.io = Some(key);
        let operation = cx.background_executor().spawn(async move {
            match task {
                Task::Choose(_) => choose(field, owner).map(ReadResult::Path),
                Task::ReadFilter => rules::load_filter(&file).map(ReadResult::Filter),
                _ => rules::select(&file, tool == Tool::Extensions).map(ReadResult::Selection),
            }
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = operation.await;
            let _ = this.update_in(cx, |ui, w, cx| {
                if ui.site_ui.io != Some(key) {
                    return;
                }
                ui.site_ui.io = None;
                cx.notify();
                if ui.site_ui.epoch != epoch
                    || ui.site_ui.visible != Some((t, tool))
                    || ui
                        .visible_layer()
                        .is_none_or(|l| l.target != t || l.what.tool() != Some(tool))
                {
                    return;
                }
                let Some(frame) = ui.site_ui.frames.get(&(t, tool)) else {
                    return;
                };
                if frame.view != view
                    || frame.proposal.is_some()
                    || frame.updating != replacing
                    || !ui.shared.try_borrow().is_ok_and(|c| {
                        c.b.resolve(t).is_ok() && option_origin(&c, t) == frame.origin
                    })
                {
                    return;
                }
                if previous != rules::digest(ui.text(Field::Site(field), cx).as_bytes())
                    || (field == 7
                        && original
                            != [0, 6]
                                .map(|i| rules::digest(ui.text(Field::Site(i), cx).as_bytes())))
                {
                    ui.say("输入已改变，未替换当前内容");
                    return;
                }
                match result {
                    Err(message) => ui.say(message),
                    Ok(ReadResult::Path(Some(path))) => ui.set(Field::Site(field), path, w, cx),
                    Ok(ReadResult::Path(None)) => {}
                    Ok(ReadResult::Filter(candidate)) => {
                        ui.filter_fields(&candidate, w, cx);
                        ui.say("已填入预览，检查后再保存");
                    }
                    Ok(ReadResult::Selection(rules::Selection::Theme(_)))
                        if replacing.is_some() =>
                    {
                        ui.say("主题只进入外观预览，不能替换原扩展。请从添加入口选择主题");
                    }
                    Ok(ReadResult::Selection(selection)) => {
                        if let Some(frame) = ui.site_ui.frames.get_mut(&(t, tool)) {
                            match selection {
                                rules::Selection::Theme(offer) => {
                                    frame.theme = Some(offer);
                                    frame.incoming = None;
                                }
                                rules::Selection::Package(bundle) => {
                                    frame.theme = None;
                                    frame.incoming = Some(*bundle);
                                }
                            }
                            frame.view = View::Review;
                        }
                        if let Some(l) = ui
                            .stack
                            .last_mut()
                            .or_else(|| ui.dock.as_mut().map(|v| &mut v.1))
                        {
                            l.scroll = 0.
                        }
                        ui.keyboard = None;
                    }
                }
            });
        })
        .detach();
        Ok(())
    }
    fn filter_fields(&mut self, f: &Filter, w: &mut Window, cx: &mut Cx) {
        self.set(Field::Site(0), f.edit_text(), w, cx);
        self.set(Field::Site(6), f.exceptions.join(" "), w, cx)
    }
    pub(crate) fn extension_button(
        &mut self,
        c: &mut Core,
        t: Target,
        index: u8,
        rect: crate::geometry::Rect,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        normal(c, t.environment)?;
        if !companion::enabled(c, index) {
            // New profiles still require a separate, explicit grant for each product.
            let tool = Tool::Extensions;
            self.show(
                c,
                crate::ui::Sheet::Tool(tool),
                Intent::ExtensionButton(index),
                rect,
                0,
                w,
                cx,
            )?;
            if let Some(frame) = self.site_ui.frames.get_mut(&(t, tool)) {
                frame.view = View::Service(index);
            }
            return Ok(());
        }
        let home = c.b.resolve(t)?.url == crate::navigation::HOME;
        self.stack.clear();
        self.keyboard = None;
        self.pending_focus = None;
        self.for_shell(w, cx);
        if !home {
            return companion::send_native(c, t, index, true, true);
        }
        // The native start page starts with a dormant request context.
        // Keep the click tied to this document until its own route is ready.
        companion::allow_home(c, t)?;
        if let Some((target, selected, None)) = self.site_ui.home_panel
            && target == t && selected == index
        {
            self.site_ui.home_panel = None;
            return Ok(());
        }
        c.ensure_network(t.environment);
        self.site_ui.home_panel = Some((t, index, None));
        cx.notify();
        Ok(())
    }

    pub(crate) fn place_home_panel(
        &mut self,
        c: &Core,
        current: Target,
        home: Option<crate::geometry::Rect>,
        elegant: bool,
        w: &Window,
    ) {
        let Some((target, index, previous)) = self.site_ui.home_panel else {
            return;
        };
        let allowed = home.filter(|_| {
            target == current
                && self.stack.is_empty()
                && companion::enabled(c, index)
                && companion::allow_home(c, target).is_ok()
        });
        let ready = c.b.env(target.environment).is_some_and(|e| e.ready());
        if allowed.is_some() && !ready && previous.is_none() {
            if c.network_waiting(target.environment) {
                return;
            }
            self.say("当前线路尚未就绪，请检查网络设置");
        }
        let view = allowed.filter(|_| ready).map_or_else(zhi_engine::Viewport::default, |area| {
            area.tail(420.)
                .viewport(crate::shell::hwnd(w), w.scale_factor())
        });
        if previous == Some((view, elegant)) {
            return;
        }
        self.site_ui.home_panel = None;
        let result = c.host.send(Command::HomePanel {
            window: self.id,
            tab: target.tab,
            env: target.environment,
            index,
            view,
            toggle: previous.is_none() && view.visible,
            elegant,
        });
        if let Err(message) = result {
            self.say(message);
        } else if view.visible {
            self.site_ui.home_panel = Some((target, index, Some((view, elegant))));
        }
    }

    pub fn site_open(&mut self, c: &mut Core, l: &Layer, w: &mut Window, cx: &mut Cx) -> Fallible {
        let tool = l.what.tool().ok_or("工具已关闭")?;
        self.site_ui.epoch = c.ticket();
        self.clear_vault_input(w, cx);
        let t = l.target;
        c.b.resolve(t)?;
        let key = (t, tool);
        if let Some(prev) = self.site_ui.visible.take() {
            let drafts = (0..=9)
                .map(|i| (i, self.text(Field::Site(i), cx)))
                .collect();
            if let Some(frame) = self.site_ui.frames.get_mut(&prev) {
                frame.drafts = drafts;
                frame.proposal = None;
                // Do not retain multi-megabyte wallpaper buffers across tools.
                if frame.theme.take().is_some() {
                    frame.view = View::Add
                }
            }
        }
        self.site_ui
            .frames
            .retain(|(old, _), _| c.b.resolve(*old).is_ok());
        if self.site_ui.frames.len() >= 16
            && !self.site_ui.frames.contains_key(&key)
            && let Some(old) = self.site_ui.frames.keys().copied().next()
        {
            self.site_ui.frames.remove(&old);
        }
        let origin = option_origin(c, t);
        let look = origin
            .as_ref()
            .and_then(|o| c.sites.book.site(t.environment, o))
            .map(|s| s.look.clone())
            .unwrap_or_default();
        let filter = c.configured_filter(t.environment);
        let mut frame = self
            .site_ui
            .frames
            .remove(&key)
            .filter(|f| f.origin == origin)
            .unwrap_or_else(|| Frame {
                origin,
                look: look.clone(),
                initial_look: Some(look),
                initial_filter: Some(filter.clone()),
                drafts: HashMap::from([(0, filter.edit_text()), (6, filter.exceptions.join(" "))]),
                ..Default::default()
            });
        frame.proposal = None;
        frame.credential = None;
        // Restoring a tool must never resume a global installation prompt.
        if let View::Acquire(i) | View::EnableSaved(i) = frame.view {
            frame.view = View::Service(i);
        }
        if tool == Tool::Passwords {
            frame.view = View::Main
        }
        if tool == Tool::Scripts && c.sites.live.get(&t).is_some_and(|s| s.pick.is_some()) {
            frame.view = View::Look
        }
        if tool == Tool::Media && c.sites.live.get(&t).is_some_and(|s| s.media_seen) {
            let _ = c.site_page(
                self.id,
                t,
                PageAction::Playback {
                    command: Player::Inspect,
                },
                ResultKind::Inspect,
                false,
            );
        }
        for i in 0..=9 {
            self.set(
                Field::Site(i),
                frame.drafts.remove(&i).unwrap_or_default(),
                w,
                cx,
            )
        }
        self.site_ui.frames.insert(key, frame);
        self.site_ui.visible = Some(key);
        Ok(())
    }
    pub fn site_action(
        &mut self,
        c: &mut Core,
        a: SiteAction,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let SiteAction::Apply(t, tool, task) = a;
        if !self
            .visible_layer()
            .is_some_and(|l| l.target == t && l.what.tool() == Some(tool))
            || self.site_ui.visible != Some((t, tool))
        {
            return Err("请重新打开原页面的工具".into());
        }
        if c.b.resolve(t)?.transient.is_some() && !task.lookup_allowed(tool) {
            return Err("临时查阅不新增授权或保存站点设置，请先转为标签".into());
        }
        let mut f = self
            .site_ui
            .frames
            .remove(&(t, tool))
            .ok_or("原页面已关闭")?;
        if f.origin != option_origin(c, t) {
            return Err("来源已变更，请重新打开".into());
        }
        let before = (f.view, f.proposal);
        let result = self.site_dispatch(c, t, tool, task, &mut f, w, cx);
        if before != (f.view, f.proposal) {
            if let Some(l) = self
                .stack
                .last_mut()
                .or_else(|| self.dock.as_mut().map(|v| &mut v.1))
            {
                l.scroll = 0.
            }
            self.keyboard = None;
        }
        self.site_ui.frames.insert((t, tool), f);
        result
    }
    #[allow(clippy::too_many_arguments)]
    fn site_dispatch(
        &mut self,
        c: &mut Core,
        t: Target,
        tool: Tool,
        task: Task,
        f: &mut Frame,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        use Task::*;
        let env = t.environment;
        let own = self.id;
        if c.b.resolve(t)?.act.restricted
            && matches!(
                task,
                MarkMedia | ResumeMedia | SaveMedia | Remember | Follow
            )
        {
            return Err("本页已暂停记录进度、更新媒体偏好及自动悬浮".into());
        }
        if f.proposal.is_some() && !matches!(task, Approve(_) | Reject) {
            return Err("请先完成或取消本次确认".into());
        }
        match task {
            ServiceSite(index, url) => {
                if f.view != View::Service(index) {
                    return Err("请重新核对扩展窗口".into());
                }
                companion::request(c, t, index, false, Some(url))?;
            }
            StopService(index, pid) => {
                if f.view != View::Service(index) {
                    return Err("请重新核对扩展窗口".into());
                }
                companion::close(c, t, index, pid)?;
            }
            Service(index, fetch) => {
                let required = if fetch {
                    View::Acquire(index)
                } else {
                    View::Service(index)
                };
                if f.view != required {
                    return Err("请重新核对扩展窗口".into());
                }
                companion::request(c, t, index, fetch, None)?;
                f.view = View::Service(index);
            }
            EnableSaved(index) => {
                if f.view != View::EnableSaved(index) {
                    return Err("请先核对普通标签扩展权限".into());
                }
                companion::enable_saved(c, t, index)?;
                f.view = View::Service(index);
            }
            DisableNative(index) | NativePanel(index, _) => {
                if f.view != View::Service(index) {
                    return Err("请在扩展详情中重新选择".into());
                }
                if let NativePanel(_, show) = task {
                    companion::show_native(c, t, index, show)?;
                    // Docked and detached tools may need another Core borrow
                    // to dismiss. Wait until dispatch has returned its borrow.
                    let shell = cx.weak_entity();
                    w.defer(cx, move |w, cx| {
                        let _ = shell.update(cx, |ui, cx| {
                            if ui
                                .visible_layer()
                                .is_some_and(|l| l.target == t && l.what.tool() == Some(tool))
                            {
                                ui.dismiss(true, w, cx);
                            }
                        });
                    });
                } else {
                    companion::disable_native(c, t, index)?;
                    self.say("已撤销授权，请完全退出并重启以停止扩展");
                }
            }
            ThemeColor(accent, index) => {
                f.theme
                    .as_mut()
                    .ok_or("请重新选择主题")?
                    .color(accent, index)?;
            }
            ThemeImage(index) => {
                f.theme.as_mut().ok_or("请重新选择主题")?.image(index)?;
            }
            PreviewTheme => {
                normal(c, env)?;
                if tool != Tool::Extensions || f.view != View::Review || f.updating.is_some() {
                    return Err("请在主题预览中核对原始内容".into());
                }
                let offer = f.theme.take().ok_or("请重新选择主题")?;
                f.view = View::Add;
                let (title, base, accent, background) = (*offer).take();
                self.theme_offer(c, title, base, accent, background, w, cx)?;
            }
            CheckPermissions => {
                c.site_permissions(own, t, None)?;
                f.view = View::Permissions;
            }
            Measure => {
                c.measure_sites(own, env)?;
                f.view = View::Inventory;
            }
            DarkPage | DarkDefault | DarkSite(_) => {
                if tool != Tool::Scripts || f.view != View::DarkMode {
                    return Err("请从网页暗色设置操作".into());
                }
                let origin = web_origin(c, t)?;
                if task == DarkPage {
                    return c.site_dark(own, t, !c.b.resolve(t)?.act.dark);
                }
                c.save_sites(
                    own,
                    env,
                    Saved::Dark(t),
                    "已保存，其他标签刷新后生效",
                    |book| {
                        if let DarkSite(choice) = task {
                            book.site_mut(env, &origin).dark = choice;
                        } else {
                            let policy = book.policy_mut(env);
                            policy.dark = !policy.dark;
                        }
                        Ok(())
                    },
                )?;
            }
            Seal if tool == Tool::Passwords => self.stage_secret(c, t, f, w, cx)?,
            Seal => return Err("入口无效".into()),
            Ask(
                Critical::Fill(id) | Critical::DeleteAccount(id) | Critical::ForgetAccount(id, _),
            ) if !c.sites.vault_entries(env).any(|entry| entry.id == id) => {
                return Err("账号已移除".into());
            }
            Ask(decision) => f.proposal = Some((c.ticket(), c.sites.book.revision, decision)),
            Approve(id) => {
                let (ticket, rev, decision) = f.proposal.take().ok_or("确认已过期")?;
                if ticket != id || rev != c.sites.book.revision {
                    return Err("配置已改变，请再次核对".into());
                }
                if let Critical::Offer(request, index) = decision {
                    if tool != Tool::Scripts || f.view != View::Main {
                        return Err("请从原页面的用户脚本面板核对".into());
                    }
                    return self.site_offer(c, t, (request, index), w, cx);
                }
                self.site_confirm(c, t, f, decision, crate::shell::hwnd(w))?;
            }
            Reject => {
                if let Some((_, _, Critical::Offer(request, index))) = f.proposal.take() {
                    c.sites.live_mut(t).forget_offer((request, index));
                }
                f.credential = None;
            }
            Reload => {
                let tab = c.b.resolve(t)?;
                if tab.act.dirty || tab.act.non_replayable || tab.act.controlled {
                    return Err("原网页有未保存内容、不可重放或正在受控".into());
                }
                c.act(t.tab, Action::Reload)?
            }
            Go(view) => {
                if view != View::Review {
                    f.theme = None
                }
                if tool == Tool::Passwords {
                    self.clear_vault_input(w, cx);
                    if let View::Vault(Some(id)) = view {
                        let origin = web_origin(c, t)?;
                        let label = c
                            .sites
                            .vault_entries(env)
                            .find(|e| e.id == id && e.origin == origin)
                            .ok_or("账号已移除")?;
                        self.set(Field::Site(10), label.label.clone(), w, cx)
                    }
                }
                if view == View::Add && f.view != View::Review {
                    f.updating = None;
                    f.incoming = None
                }
                if view == View::EditFilter {
                    let current = c.configured_filter(env);
                    if f.initial_filter.as_ref() != Some(&current) {
                        self.filter_fields(&current, w, cx)
                    }
                    f.initial_filter = Some(current);
                }
                if view == View::Look && f.look == f.initial_look.clone().unwrap_or_default() {
                    let look = c
                        .sites
                        .book
                        .site(env, &web_origin(c, t)?)
                        .map(|s| s.look.clone())
                        .unwrap_or_default();
                    f.look = look.clone();
                    f.initial_look = Some(look);
                }
                f.view = view
            }
            Choose(_) | Import | ReadFilter => {
                normal(c, env)?;
                self.read_site_file(c, t, tool, f, task, w, cx)?;
            }
            Inline(css) => {
                normal(c, env)?;
                f.incoming = Some(Bundle::inline(
                    &self.text(Field::Site(1), cx),
                    &self.text(Field::Site(if css { 3 } else { 2 }), cx),
                    css,
                )?);
                f.view = View::Review
            }
            Update(id) => {
                let old = c.sites.book.item(env, id).ok_or("原项目已移除")?;
                f.updating = Some((id, old.generation));
                f.incoming = None;
                f.view = View::Add
            }
            CopyHash(id) => {
                let b = c.sites.book.item(env, id).ok_or("项目已移除")?;
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(b.active.digest.clone()));
                self.say("已复制 SHA-256")
            }
            Example => self.set(
                Field::Site(0),
                "doubleclick.net googlesyndication.com",
                w,
                cx,
            ),
            PauseFilter => {
                let paused = c.sites.paused.remove(&env);
                if !paused {
                    c.sites.paused.insert(env);
                }
                if c.routes.contains(&env)
                    && let Err(e) = c.site_filter(env)
                {
                    if paused {
                        c.sites.paused.insert(env);
                    } else {
                        c.sites.paused.remove(&env);
                    }
                    return Err(e);
                }
                c.repaint();
            }
            ProbeFilter => {
                f.probe = None;
                if tool != Tool::Filter || f.view != View::EditFilter {
                    return Err("请打开域名编辑面板".into());
                }
                let draft = Filter::parse(
                    &self.text(Field::Site(0), cx),
                    &self.text(Field::Site(6), cx),
                )?;
                let resource = self.text(Field::Site(9), cx);
                let origin = f
                    .origin
                    .as_deref()
                    .ok_or("请从普通网页打开试算".to_string())?;
                let site = rules::host(origin).ok_or("缺少来源域名")?;
                let stamp = now();
                let extensions = c
                    .sites
                    .book
                    .policy(env)
                    .into_iter()
                    .flat_map(|p| p.items.iter())
                    .filter(|p| {
                        p.active.blocked.is_empty()
                            && p.grants
                                .get(origin)
                                .is_some_and(|g| g.network_expiry > stamp)
                    })
                    .map(|p| p.active.network.as_slice())
                    .collect::<Vec<_>>();
                f.probe = Some(format!(
                    "上次试算 · {site} 请求 {}",
                    draft.explain(&site, &resource, &extensions)?
                ));
                c.repaint();
            }
            SaveFilter | ToggleFilter | ToggleException | UndoFilter => {
                f.probe = None;
                let old = c.configured_filter(env);
                let mut next = old.clone();
                match task {
                    SaveFilter => {
                        if f.initial_filter.as_ref() != Some(&old) {
                            return Err("另一窗口更新了规则，请返回核对".into());
                        }
                        next = Filter::parse(
                            &self.text(Field::Site(0), cx),
                            &self.text(Field::Site(6), cx),
                        )?;
                    }
                    ToggleFilter => {
                        if next.blocked.is_empty() && next.advanced.is_empty() {
                            f.view = View::EditFilter;
                            f.initial_filter = Some(old);
                            return Ok(());
                        }
                        next.on = !next.on;
                    }
                    ToggleException => {
                        let h = rules::host(&web_origin(c, t)?).ok_or("需要网站域名")?;
                        if next.exceptions.contains(&h) {
                            next.exceptions.retain(|v| v != &h)
                        } else if next.exceptions.iter().any(|d| rules::matches_host(d, &h)) {
                            return Err("上级域名已设例外，请到规则中调整".into());
                        } else {
                            next.exceptions.push(h)
                        }
                    }
                    _ => {
                        next = c
                            .sites
                            .book
                            .policy(env)
                            .and_then(|p| p.previous.clone())
                            .ok_or("还没有可恢复的规则")?
                    }
                }
                if !next.valid() {
                    return Err("域名格式或条数超出限制".into());
                }
                c.save_sites(
                    own,
                    env,
                    Saved::Filter,
                    "已更新本环境规则，已有资源可刷新后重试",
                    |b| {
                        let p = b.policy_mut(env);
                        p.previous = Some(old);
                        p.filter = Some(next.clone());
                        Ok(())
                    },
                )?;
                self.filter_fields(&next, w, cx);
                f.initial_filter = Some(next);
                f.view = View::Main;
            }
            BlockPrompts | Remember | SaveMedia | ForgetMedia | QuietToday | Follow => {
                let origin = web_origin(c, t)?;
                let media = c.sites.live.get(&t).map(|s| s.media).unwrap_or_default();
                if matches!(task, SaveMedia | Remember)
                    && !c.sites.live.get(&t).is_some_and(|s| s.media_seen)
                    && !c
                        .sites
                        .book
                        .site(env, &origin)
                        .is_some_and(|s| s.media.is_some())
                {
                    return Err("尚未发现播放器，暂不能保存媒体设置".into());
                }
                c.save_sites(own, env, Saved::Plain, "已保存本站偏好", |b| {
                    let p = b.site_mut(env, &origin);
                    match task {
                        BlockPrompts => p.deny = !p.deny,
                        Follow => p.auto_pip = !p.auto_pip,
                        SaveMedia => p.media = Some(media),
                        ForgetMedia => p.bookmark = None,
                        QuietToday => p.quiet_until = media::next_midnight(),
                        _ => p.media = if p.media.is_some() { None } else { Some(media) },
                    }
                    Ok(())
                })?;
            }
            MarkMedia => {
                normal(c, env)?;
                let key = media::key(&c.b.resolve(t)?.url);
                c.site_page(
                    own,
                    t,
                    PageAction::Playback {
                        command: Player::Inspect,
                    },
                    ResultKind::MediaMark(key),
                    true,
                )?;
            }
            ResumeMedia => {
                normal(c, env)?;
                let origin = web_origin(c, t)?;
                let key = media::key(&c.b.resolve(t)?.url);
                let mark = c
                    .sites
                    .book
                    .site(env, &origin)
                    .and_then(|v| v.bookmark)
                    .filter(|v| v.key == key && v.valid())
                    .ok_or("当前网页与记录不一致，请返回原页")?;
                c.site_page(
                    own,
                    t,
                    PageAction::MediaPosition {
                        index: mark.index,
                        duration: mark.duration,
                        position: mark.position,
                    },
                    ResultKind::Playback,
                    true,
                )?;
            }
            Language => c.save_sites(
                own,
                env,
                Saved::Privacy,
                "网页语言偏好已保存，刷新后生效",
                |b| {
                    let p = b.policy_mut(env);
                    p.english = Some(!p.english.unwrap_or(false));
                    Ok(())
                },
            )?,
            Playback(command) => c.site_page(
                own,
                t,
                PageAction::Playback { command },
                ResultKind::Playback,
                true,
            )?,
            Pip => c.site_page(own, t, PageAction::PictureInPicture, ResultKind::Pip, true)?,
            Mute => c.act(
                t.tab,
                if c.b.resolve(t)?.act.muted {
                    Action::Unmute
                } else {
                    Action::Mute
                },
            )?,
            Speed(_) | Adjust(..) => {
                let mut m = c.sites.live.get(&t).map(|s| s.media).unwrap_or_default();
                if let Adjust(vol, rate) = task {
                    m.volume = (m.volume as i16 + vol).clamp(0, 100) as _;
                    m.rate = (m.rate as i16 + rate).clamp(25, 400) as _;
                } else if let Speed(rate) = task {
                    m.rate = rate
                }
                c.site_page(
                    own,
                    t,
                    PageAction::Media {
                        volume: if matches!(task, Speed(_) | Adjust(0, _)) {
                            -1.
                        } else {
                            m.volume as f64 / 100.
                        },
                        rate: if matches!(task, Adjust(_, 0)) {
                            -1.
                        } else {
                            m.rate as f64 / 100.
                        },
                    },
                    ResultKind::Playback,
                    true,
                )?;
            }
            Pick => {
                c.site_page(own, t, PageAction::Pick, ResultKind::Pick, true)?;
                self.dismiss(true, w, cx);
                self.say("请选择网页元素，按 Esc 取消")
            }
            Adopt | IgnorePick => {
                let picked = c.sites.live_mut(t).pick.take().ok_or("还没有选中元素")?;
                if task == Adopt {
                    self.set(Field::Site(5), picked, w, cx)
                }
            }
            Tune(..) | ResetLook | Restore(_) | Hide | Preview => {
                let selector = self.text(Field::Site(5), cx).trim().to_owned();
                let mut look = f.look.clone();
                match task {
                    ResetLook => look = Look::default(),
                    Tune(ds, dw) => {
                        if ds != 0 {
                            look.size = ((if look.size == 0 { 16 } else { look.size as i16 }) + ds)
                                .clamp(10, 48) as u16
                        }
                        if dw != 0 {
                            look.width = ((if look.width == 0 {
                                960
                            } else {
                                look.width as i16
                            }) + dw)
                                .clamp(320, 1800) as u16
                        }
                    }
                    Restore(n) => {
                        if n >= look.hidden.len() {
                            return Err("该元素已恢复".into());
                        }
                        look.hidden.remove(n);
                    }
                    _ => {
                        if !store::selector(&selector) {
                            return Err("仅支持简单类名、标识或元素路径".into());
                        }
                        if task == Hide && !look.hidden.contains(&selector) {
                            if look.hidden.len() >= 32 {
                                return Err("每个来源最多隐藏 32 个选择器".into());
                            }
                            look.hidden.push(selector.clone())
                        }
                    }
                }
                c.site_look(
                    own,
                    t,
                    &look,
                    if task == Preview { &selector } else { "" },
                    true,
                )?;
                f.look = look;
            }
            SaveLook => {
                let origin = web_origin(c, t)?;
                if c.b.resolve(t)?.act.restricted
                    || !c
                        .sites
                        .live
                        .get(&t)
                        .is_some_and(|s| s.verified_look(&f.look))
                {
                    return Err("当前排版尚未通过预览。请检查未命中的规则，或恢复后再保存".into());
                }
                c.save_sites(own, env, Saved::Plain, "已保存本站排版", |b| {
                    let previous = b
                        .site(env, &origin)
                        .map(|s| s.look.clone())
                        .unwrap_or_default();
                    if f.initial_look.as_ref() != Some(&previous) {
                        return Err("另一窗口更新了排版，原设置已保留".into());
                    }
                    b.site_mut(env, &origin).look = f.look.clone();
                    Ok(())
                })?;
                f.initial_look = Some(f.look.clone())
            }
        }
        Ok(())
    }
    fn site_confirm(
        &mut self,
        c: &mut Core,
        t: Target,
        f: &mut Frame,
        decision: Critical,
        owner: isize,
    ) -> Fallible {
        use Critical::*;
        let env = t.environment;
        let own = self.id;
        match decision {
            Offer(..) => return Err("请重新核对脚本建议".into()),
            SetPermission(change) => c.site_permissions(own, t, Some(change))?,
            OpenAddon(id, options) => c.site_addon(own, owner, t, id, options)?,
            Network(id, key, allow) => {
                let origin = if allow {
                    let here = web_origin(c, t)?;
                    if rules::origin_key(&here) != key || c.b.resolve(t)?.act.controlled {
                        return Err("原站点或控制状态已改变，请重新核对".into());
                    }
                    here
                } else {
                    c.sites
                        .book
                        .item(env, id)
                        .and_then(|p| p.grants.keys().find(|site| rules::origin_key(site) == key))
                        .cloned()
                        .ok_or("原授权已移除")?
                };
                c.save_sites(
                    own,
                    env,
                    Saved::Filter,
                    "已更新扩展的站点拦截授权",
                    |book| {
                        let entry = book.item_mut(env, id)?;
                        if allow
                            && (entry.active.network.is_empty() || !entry.active.blocked.is_empty())
                        {
                            return Err("没有可启用的静态规则".into());
                        }
                        let grant = entry.grants.entry(origin.clone()).or_default();
                        grant.network(if allow { now() + 30 * 86400 * 1000 } else { 0 });
                        if grant.until <= now() {
                            entry.grants.remove(&origin);
                        }
                        Ok(())
                    },
                )?;
            }
            SaveAccount | DeleteAccount(_) | Fill(_) => self.confirm_vault(c, t, f, decision)?,
            ForgetAccount(id, key) => {
                normal(c, env)?;
                if c.b.resolve(t)?.act.controlled {
                    return Err("请先取回页面控制，再管理本机账号".into());
                }
                c.save_sites(
                    own,
                    env,
                    Saved::RemoveAccount(id),
                    "已移除此环境内的本机账号",
                    |book| {
                        let entries = &mut book.policy_mut(env).credentials;
                        let index = entries
                            .iter()
                            .position(|v| v.id == id && rules::origin_key(&v.origin) == key)
                            .ok_or("原账号已移除，请刷新")?;
                        entries.remove(index);
                        Ok(())
                    },
                )?;
            }
            PromptAgain(key) => {
                normal(c, env)?;
                c.save_sites(
                    own,
                    env,
                    Saved::Plain,
                    "已取消自动拒绝，内核已有设置可单独检查",
                    |book| {
                        let (_, policy) = book
                            .policy_mut(env)
                            .origins
                            .iter_mut()
                            .find(|(site, policy)| policy.deny && rules::origin_key(site) == key)
                            .ok_or("该来源已恢复询问")?;
                        policy.deny = false;
                        Ok(())
                    },
                )?;
            }
            ClearCurrent { cookies } => {
                let origin = web_origin(c, t)?;
                if c.b.resolve(t)?.act.dirty {
                    return Err("先保存网页中的未提交内容，再清理本站数据".into());
                }
                c.grant_end(t.tab);
                c.site_command(own, t, ResultKind::ClearCurrent, |request| {
                    Command::ClearOrigin {
                        tab: t.tab,
                        doc: t.document,
                        origin,
                        cookies,
                        data: !cookies,
                        request,
                    }
                })?;
            }
            Clear { cookies, cache } => {
                normal(c, env)?;
                if !c.routes.contains(&env) || c.network_waiting(env) {
                    return Err("原浏览环境未就绪，请等待后重试".into());
                }
                if c.sites.clearing.contains_key(&env) {
                    return Err("此环境正在清理".into());
                }
                let controlled =
                    c.b.tabs
                        .iter()
                        .filter(|tab| tab.environment == env && tab.act.controlled)
                        .map(|tab| tab.id)
                        .collect::<Vec<_>>();
                for id in controlled {
                    c.grant_end(id)
                }
                let request = c.ticket();
                c.host.send(Command::Clear {
                    env,
                    request,
                    cookies,
                    cache,
                })?;
                c.sites.feedback.remove(&env);
                c.sites.clearing.insert(env, (own, request, Instant::now()));
            }
            Install => {
                let next = f
                    .incoming
                    .clone()
                    .filter(|b| b.verify() && b.blocked.is_empty())
                    .ok_or("包不可安装，请核对内容")?;
                c.save_sites(
                    own,
                    env,
                    Saved::Filter,
                    "已安装，默认停用。请单独授权可信来源",
                    |b| {
                        if b.policy(env)
                            .is_some_and(|p| p.items.iter().any(|i| i.active.digest == next.digest))
                        {
                            return Err("已安装相同内容".into());
                        }
                        if let Some(sig) = &next.signature
                            && b.policy(env).is_some_and(|p| {
                                p.items.iter().any(|i| {
                                    Some(i.id) != f.updating.map(|v| v.0)
                                        && i.active
                                            .signature
                                            .as_ref()
                                            .is_some_and(|other| other.id == sig.id)
                                })
                            })
                        {
                            return Err("此扩展已安装，请从原项目选择本机更新".into());
                        }
                        if let Some((id, generation)) = f.updating {
                            let old = b.item_mut(env, id)?;
                            if old.generation != generation {
                                return Err("原项目已更改，请重新选择更新文件".into());
                            }
                            old.replace(next)?;
                        } else {
                            b.seq = b.seq.checked_add(1).ok_or("项目编号异常")?;
                            let id = b.seq;
                            b.policy_mut(env).items.push(Installed {
                                id,
                                generation: 0,
                                active: next,
                                previous: None,
                                grants: Default::default(),
                                store: Default::default(),
                                previous_store: Default::default(),
                            });
                        }
                        Ok(())
                    },
                )?;
                f.incoming = None;
                f.updating = None;
                f.view = View::Main;
            }
            Authorize {
                item,
                script,
                always,
            } => {
                let origin = web_origin(c, t)?;
                let tab = c.b.resolve(t)?;
                let entry = c.sites.book.item(env, item).ok_or("该项已移除")?;
                if tab.act.restricted {
                    return Err("原网页已进入保护状态，未授予新的运行权限".into());
                }
                if !entry.active.matches_url(&tab.url)
                    || !entry.active.blocked.is_empty()
                    || (if script {
                        entry.active.js.is_empty()
                    } else {
                        entry.active.css.is_empty()
                    })
                {
                    return Err("不在允许范围内".into());
                }
                if !always {
                    return c.run_bundle(own, t, item, script, false, true);
                }
                c.save_sites(own, env, Saved::Script(t, item, script), "已授权", |b| {
                    let grant = b.item_mut(env, item)?.grants.entry(origin).or_default();
                    grant.grant(script, now() + 30 * 86400 * 1000);
                    Ok(())
                })?;
            }
            RevokeSite | ResetSite => {
                let origin = web_origin(c, t)?;
                c.save_sites(
                    own,
                    env,
                    Saved::Filter,
                    "已更新本站设置，刷新原网页以结束已运行的代码",
                    |b| {
                        let p = b.policy_mut(env);
                        if decision == RevokeSite {
                            for entry in &mut p.items {
                                if entry.grants.contains_key(&origin) {
                                    entry.cancel_writes();
                                }
                                entry.grants.remove(&origin);
                            }
                        } else {
                            p.origins.remove(&origin);
                        }
                        Ok(())
                    },
                )?;
                if decision == RevokeSite {
                    // A one-shot user script can have ephemeral suggestions
                    // with no saved grant. Drop them for this origin only.
                    for (target, state) in &mut c.sites.live {
                        if target.environment == env
                            && c.b
                                .resolve(*target)
                                .ok()
                                .and_then(|tab| rules::origin(&tab.url))
                                .as_deref()
                                == Some(origin.as_str())
                        {
                            state.invalidate_offers()
                        }
                    }
                }
            }
            Revoke(id) | RevokeOrigin(id, _, _) | Rollback(id) | Remove(id) | ClearStore(id) => {
                if c.sites
                    .pending
                    .values()
                    .any(|p| matches!(&p.kind,ResultKind::Script{item,..} if *item==id))
                    || c.sites.stores.iter().any(|p| p.item == id)
                {
                    return Err("请等待正在运行的代码结束再试".into());
                }
                c.save_sites(
                    own,
                    env,
                    Saved::Filter,
                    "已保存变更，刷新原网页可结束已运行的代码",
                    |b| {
                        let entry = b.item_mut(env, id)?;
                        entry.cancel_writes();
                        match decision {
                            Revoke(_) => entry.grants.clear(),
                            RevokeOrigin(_, key, script) => {
                                let site = entry
                                    .grants
                                    .keys()
                                    .find(|v| rules::origin_key(v) == key)
                                    .cloned()
                                    .ok_or("该授权已移除")?;
                                let grant = entry.grants.get_mut(&site).ok_or("该授权已移除")?;
                                grant.grant(script, 0);
                                if grant.until <= now() {
                                    entry.grants.remove(&site);
                                }
                            }
                            ClearStore(_) => {
                                entry.store.clear();
                                entry.previous_store.clear();
                            }
                            Rollback(_) => entry.rollback()?,
                            _ => b.policy_mut(env).items.retain(|p| p.id != id),
                        }
                        Ok(())
                    },
                )?;
                if matches!(decision, Remove(_)) {
                    f.view = View::Main
                }
            }
            ThirdParty(block) => c.save_sites(
                own,
                env,
                Saved::Privacy,
                "已保存本环境第三方 Cookie 设置",
                |b| {
                    b.policy_mut(env).third_party = Some(block);
                    Ok(())
                },
            )?,
        }
        Ok(())
    }
}
