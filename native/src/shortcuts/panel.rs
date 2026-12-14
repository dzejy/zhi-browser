use super::*;
fn describe(code: Option<&u32>) -> (&'static str, Tone) {
    match code {
        Some(0) => ("系统已注册，一次按键只处理一次", Tone::Good),
        Some(1409) => (
            "此键已被其他应用占用。请改用例如 Ctrl+Alt+U，应用内快捷键仍可用",
            Tone::Warn,
        ),
        Some(&u32::MAX) => ("隔离测试不注册系统快捷键", Tone::Subtle),
        Some(_) => ("Windows 未接受此快捷键，请更换组合", Tone::Warn),
        None => ("等待系统确认", Tone::Subtle),
    }
}
impl Shell {
    pub fn keys_panel(&self, c: &Core, l: &Layer, m: &mut Panel, cx: &Cx) {
        use KeyAction::*;
        let state = &c.b.prefs.shortcuts;
        if let Sheet::KeyEdit(i) = l.what {
            let Some(&(id, label, category, default, _)) = CATALOG.get(i) else {
                m.status("命令已变化", Tone::Warn);
                return;
            };
            m.title = label.into();
            m.badge = category.into();
            m.label(format!(
                "当前 {} · 默认 {}",
                human(state.value(id)),
                human(default)
            ));
            m.input(Field::Chord);
            let raw = self.text(Field::Chord, cx);
            let mut trial = state.clone();
            if !raw.trim().is_empty()
                && let Err(e) = trial.apply(id, &raw)
            {
                m.explain(&e, Tone::Warn)
            }
            m.action("保存按键", act(Save(i)));
            m.keys([
                ("停用", act(Disable(i)), state.value(id).is_empty()),
                ("恢复默认", act(Default(i)), false),
            ]);
            if global_allowed(id) {
                m.section("桌面入口");
                let global = state.global.contains(id);
                m.toggle("在其他应用中也启用", global, act(ToggleSystem(i)));
                if !matches!(id, "browser:desktop" | "command-palette:toggle") {
                    m.explain("在外部按下时只唤起浏览器并核对本机目标。不会截取其他程序画面或向其他应用发送按键。",Tone::Subtle);
                }
                if global {
                    let (tag, tone) = describe(c.hotkeys.status.get(id));
                    m.explain(tag, tone);
                    m.key("重新尝试注册", act(Recheck))
                }
            }
            m.explain("可输入 Ctrl+Shift+K 一类的组合。使用键盘录入时按下组合即可填写，Enter 保存，Esc 取消。",Tone::Subtle);
            return;
        }
        m.input(Field::KeyQuery);
        let q = self.text(Field::KeyQuery, cx).trim().to_ascii_lowercase();
        if q.is_empty() {
            let i = CATALOG
                .iter()
                .position(|v| v.0 == "browser:desktop")
                .unwrap();
            m.button(
                "⌕",
                "桌面搜索",
                human(state.value("browser:desktop")),
                act(Edit(i)),
            );
            if state.global.contains("browser:desktop") {
                let (tag, tone) = describe(c.hotkeys.status.get("browser:desktop"));
                m.explain(tag, tone)
            } else {
                m.label("默认只在浏览器内生效。可编辑后单独开启系统键。")
            }
            m.toggle(
                "从外部呼出时带入主动选中的文字",
                state.selection,
                act(SelectText),
            );
            m.explain("仅主动按下已启用的搜索键时读取选区。遇到密码框、没有选区或应用不支持时留空。不读取剪贴板。",Tone::Subtle);
            m.toggle(
                "用 Ctrl + T 悬浮新建，提交前不创建",
                state.floating_new,
                act(Floating),
            );
            m.key("打开悬浮搜索", act(ShowSearch));
            if !state.migrated.is_empty() {
                m.section("4.0 的系统快捷键");
                for id in &state.migrated {
                    if let Some(i) = CATALOG.iter().position(|v| v.0 == id) {
                        m.button("⌘", label(id), human(state.value(id)), act(Edit(i)));
                    }
                }
                m.key("尝试注册上面可用的旧组合", act(RestoreGlobal))
            }
            if !state.global.is_empty() {
                m.section("系统注册结果");
                for id in &state.global {
                    let (tag, tone) = describe(c.hotkeys.status.get(id));
                    m.explain(
                        format!("{} · {} · {tag}", label(id), human(state.value(id))),
                        tone,
                    );
                }
                m.key("重新尝试", act(Recheck))
            }
            if !state.conflicts.is_empty() {
                m.section("保留的旧键位与冲突");
                for conflict in &state.conflicts {
                    m.explain(
                        format!(
                            "{} · {} · {}",
                            label(&conflict.action),
                            conflict.old,
                            conflict.reason
                        ),
                        Tone::Warn,
                    )
                }
            }
            m.key(
                "重置应用按键并注销系统键…",
                Intent::Show(Sheet::Confirm(Confirm::KeyReset)),
            );
        }
        let mut last = "";
        for (i, &(id, label, category, _, _)) in CATALOG.iter().enumerate() {
            let current = state.value(id);
            if !q.is_empty()
                && !format!("{label} {category} {id} {current}")
                    .to_ascii_lowercase()
                    .contains(&q)
            {
                continue;
            }
            if last != category {
                last = category;
                m.section(category)
            }
            m.button(
                if state.global.contains(id) {
                    "⌘"
                } else if state.custom.contains_key(id) {
                    "✦"
                } else {
                    "·"
                },
                label,
                human(current),
                act(Edit(i)),
            )
        }
        if !c.hotkeys.lab.is_empty() {
            m.section("AI 自定义动作");
            for k in &c.hotkeys.lab {
                m.button(
                    "✧",
                    "已分配给 AI 动作",
                    human(&format!("ctrl+alt+{k}")),
                    Intent::Tool(Tool::Ai),
                )
            }
        }
    }
    pub fn keys_action(
        &mut self,
        c: &mut Core,
        op: KeyAction,
        r: Rect,
        d: u8,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        use KeyAction::*;
        let current = &mut c.b.prefs.shortcuts;
        match op {
            Edit(i) => return self.show(c, Sheet::KeyEdit(i), act(op), r, d, w, cx),
            Save(i) | Disable(i) | Default(i) | ToggleSystem(i) => {
                let (id, _, _, default, _) = *CATALOG.get(i).ok_or("原命令已失效")?;
                if self.pop().is_none_or(|l| l.what != Sheet::KeyEdit(i)) {
                    return Err("请重新选择命令".into());
                }
                if let Some((index, before)) = &self.surfaces.key_before
                    && (*index != i || before != current.value(id))
                {
                    return Err(format!(
                        "其他窗口已把该按键改为 {}，请重新打开比较",
                        human(current.value(id))
                    ));
                }
                if op == ToggleSystem(i) {
                    if !current.global.remove(id) {
                        current.system_key(id)?;
                        current.global.insert(id.into());
                    }
                } else {
                    let value = match op {
                        Default(_) => default.into(),
                        Disable(_) => String::new(),
                        _ => {
                            let s = canonical(&self.text(Field::Chord, cx))?;
                            if c.hotkeys.lab.iter().any(|k| s == format!("ctrl+alt+{k}")) {
                                return Err("该组合已用于 AI 动作，请在 AI 设置中先解除分配".into());
                            }
                            s
                        }
                    };
                    current.apply(id, &value)?;
                    let saved = current.value(id).to_owned();
                    self.surfaces.key_before = Some((i, saved.clone()));
                    self.set(Field::Chord, saved, w, cx);
                    self.say(if op == Disable(i) {
                        "已停用"
                    } else {
                        "快捷键已保存"
                    })
                }
            }
            RestoreGlobal => {
                for id in current.migrated.clone() {
                    if current.system_key(&id).is_ok() {
                        current.global.insert(id);
                    }
                }
            }
            SelectText => current.selection = !current.selection,
            Floating => current.floating_new = !current.floating_new,
            Recheck => {
                c.hotkeys.retry = true;
                self.say("正在核对系统快捷键")
            }
            Stop => {
                return c.act(
                    self.context_tab(&c.b).ok_or("原页已关闭")?.id,
                    zhi_engine::Action::Stop,
                );
            }
            Reload(hard) => {
                let Some(t) = self.context_tab(&c.b) else {
                    return Err("原页已关闭".into());
                };
                if t.internal() {
                    return self.execute(c, Intent::Tool(Tool::Reload), r, 0, w, cx);
                }
                return c.act(
                    t.id,
                    if hard {
                        zhi_engine::Action::HardReload
                    } else {
                        zhi_engine::Action::Reload
                    },
                );
            }
            Fire(i) => {
                if let Some(l) = self.pop().filter(|l| l.what == Sheet::Global(i))
                    && self.context_tab(&c.b).map(Tab::target) != Some(l.target)
                {
                    return Err("原文档已变化，取消本次执行".into());
                }
                let id = CATALOG.get(i).ok_or("命令列表已变更")?.0;
                let intent = self.command_for(c, id)?;
                self.stack.clear();
                return self.execute(c, intent, r, 0, w, cx);
            }
            ShowSearch => return self.desktop_open(c, false, w, cx),
        }
        c.b.prefs.desktop_key = c.b.prefs.shortcuts.global.contains("browser:desktop");
        c.changed();
        c.flush()?;
        Ok(())
    }
}
