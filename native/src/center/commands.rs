use super::*;
use std::collections::HashSet;
fn fact(id: &str) -> (&'static str, &'static str, &'static str) {
    match id {
        "tab:close" => (
            "当前标签，检查保护和草稿",
            "可恢复持久标签的地址",
            "未提交的网页表单无法恢复",
        ),
        "tab:restore" => ("此工作区的最近关闭列表", "可再次关闭", "无痕页不会进入列表"),
        "tab:hibernate-others" => (
            "当前工作区可回收的标签",
            "再次访问可唤醒",
            "保留音视频、编辑与受控页",
        ),
        "screenshot:capture" | "screenshot:long" => {
            ("可见网页和它的原文档", "取消草稿", "不自动保存、复制或发送")
        }
        "screenshot:pin" => ("当前截图", "可关闭贴图", "原稿撤回后不可再发送"),
        "translate:page" | "ai:toggle" => {
            ("授权来源和服务", "发送前可取消", "已交给服务的内容无法撤回")
        }
        "agent:open" => ("仅授权的网页与操作", "随时取回", "启动工具不自动授予控制权"),
        "proxy:toggle" => (
            "当前标签所属的浏览环境",
            "可切回原线路",
            "实际生效以核验结果为准",
        ),
        "page:print" | "page:save" | "page:pdf" => (
            "当前文档和本机用户选择",
            "提交前可取消",
            "已写文件或已提交打印不能撤销",
        ),
        "browser:file" => ("手选本地文档", "可关闭预览", "不存在或无法读取时保留原页"),
        "browser:privacy" => ("界面所列站点和记录", "清理前可取消", "清理后不保证恢复"),
        "browser:desktop" => ("当前普通窗口", "Esc 返回", "选区读取需要另行启用"),
        v if v.starts_with("page:copy-") => {
            ("当前标签与系统剪贴板", "不可撤销", "新内容替换原剪贴板文本")
        }
        v if v.starts_with("nav:") => (
            "当前网页及其身份",
            "按可用前进后退历史返回",
            "加载失败可核对线路后重试",
        ),
        v if v.starts_with("space:") => (
            "当前窗口内的工作区和标签",
            "可返回原工作区",
            "不会把登录数据复制到其他身份",
        ),
        v if v.starts_with("devtools:") => (
            "原文档与本机开发者工具",
            "可关闭",
            "开发者工具中的变更需自行核对",
        ),
        _ => (
            "当前窗口及其活动标签",
            "可关闭界面或反向调整",
            "原目标关闭或身份变化时重新选择",
        ),
    }
}
fn pin(m: &mut Panel, prefs: &prefs::Prefs, value: Favorite) {
    let on = prefs.quick_menu.contains(&value);
    if value.valid() {
        m.toggle("固定到超级菜单", on, entry(Op::Pin(value)))
    }
}
pub fn pin_tool(m: &mut Panel, p: &prefs::Prefs, t: Tool) {
    pin(m, p, Favorite::Tool(t))
}
fn result(v: &Favorite) -> Option<(String, Intent)> {
    match v {
        Favorite::Command(id) => {
            let (i, (_, name, _, _, _)) =
                CATALOG.iter().enumerate().find(|(_, item)| item.0 == id)?;
            Some((name.to_string(), entry(Op::Execute(i))))
        }
        Favorite::Tool(t) => Some((t.label().into(), Intent::Tool(*t))),
    }
}
impl Shell {
    pub fn menu_start(&self, c: &Core, l: &Layer, m: &mut Panel) {
        let prefs = &c.b.prefs;
        m.keys([
            ("＋ 标签", Intent::NewTab, true),
            ("新窗口", Intent::NewWindow, false),
            ("无痕", Intent::Private, false),
        ]);
        m.keys([
            ("工作区", at(Sheet::Spaces), false),
            ("现场", Intent::Tool(Tool::Time), false),
            ("资料库", Intent::Tool(Tool::Library), false),
        ]);
        let pinned = prefs
            .quick_menu
            .iter()
            .filter_map(result)
            .map(|(title, action)| (title, action, false))
            .collect::<Vec<_>>();
        if !pinned.is_empty() {
            m.section("已固定");
            m.chips(pinned, 2)
        }
        if !c.b.private(l.target.tab) {
            let recent = prefs
                .recent_tools
                .iter()
                .filter(|k| !prefs.quick_menu.contains(&Favorite::Tool(**k)))
                .filter(|k| {
                    !matches!(
                        k,
                        Tool::Home
                            | Tool::Back
                            | Tool::Print
                            | Tool::Dev
                            | Tool::Screenshot
                            | Tool::Clipboard
                            | Tool::Command
                    )
                })
                .take(4)
                .map(|k| (k.label().to_owned(), Intent::Tool(*k), false))
                .collect::<Vec<_>>();
            if !recent.is_empty() {
                m.section("最近使用");
                m.chips(recent, 2)
            }
        }
        m.keys([
            ("命令目录", show(View::Commands), false),
            ("快捷键", at(Sheet::Keyboard), false),
            ("全部工具", show(View::Directory), false),
        ]);
        m.button(
            "⏻",
            "关闭窗口",
            "同时停止后台保留",
            Intent::Life(crate::lifetime::Op::Quit),
        );
        m.section("常用工具")
    }
    pub fn catalogue(&self, c: &Core, l: &Layer, m: &mut Panel, cx: &Cx, view: View) {
        let p = &c.b.prefs;
        let filter = self.text(Field::SettingsQuery, cx).trim().to_lowercase();
        match view {
            View::Directory => {
                m.input(Field::SettingsQuery);
                let mut seen = HashSet::new();
                for (i, title) in settings::GROUPS.iter().enumerate() {
                    let terms = settings::tools(i)
                        .iter()
                        .copied()
                        .filter(|t| {
                            seen.insert(*t)
                                && (title.contains(&filter) || search::matches_tool(*t, &filter))
                        })
                        .collect::<Vec<_>>();
                    if terms.is_empty() {
                        continue;
                    }
                    m.section(*title);
                    for tool in terms {
                        m.tool(tool)
                    }
                }
                let rest = prefs::all_tools()
                    .into_iter()
                    .filter(|t| !seen.contains(t) && search::matches_tool(*t, &filter))
                    .collect::<Vec<_>>();
                if !rest.is_empty() {
                    m.section("网页与窗口操作");
                    for tool in rest {
                        m.tool(tool)
                    }
                }
                m.line();
                button(m, "⌘", "命令、场景与快捷键", "", View::Commands)
            }
            View::Commands => {
                m.input(Field::SettingsQuery);
                m.explain(
                    "先选择命令，查看它会作用于哪个页面。可设按键、固定到菜单或在目标窗口打开。",
                    Tone::Subtle,
                );
                let mut found = 0;
                for (i, &(id, label, kind, _, _)) in CATALOG.iter().enumerate() {
                    let binding = shortcuts::human(p.shortcuts.value(id));
                    if !format!("{id} {label} {kind} {binding}")
                        .to_lowercase()
                        .contains(&filter)
                    {
                        continue;
                    }
                    found += 1;
                    m.button(
                        if p.quick_menu.contains(&Favorite::Command(id.into())) {
                            "★"
                        } else {
                            "›"
                        },
                        label,
                        binding,
                        show(View::Action(i)),
                    )
                }
                if found == 0 {
                    m.label("没有匹配的命令。可按工具名称查找。")
                }
                m.line();
                m.key(
                    "管理自定义快捷词",
                    at(Sheet::Catalog(search::Catalog::Manage)),
                );
                m.tool(Tool::Rules)
            }
            View::Action(i) => {
                let Some(&(id, label, category, _, global)) = CATALOG.get(i) else {
                    m.status("原动作已变化", Tone::Warn);
                    return;
                };
                m.title = label.into();
                m.badge = category.into();
                m.label(format!(
                    "{id}     {}",
                    shortcuts::human(p.shortcuts.value(id))
                ));
                let (scope, reversible, notice) = fact(id);
                let ready = c.b.resolve(l.target);
                if let Ok(tab) = &ready {
                    m.status(format!("当前对象   {}", tab.display()), Tone::Accent)
                }
                m.section("范围与权限");
                m.explain(scope, Tone::Normal);
                m.explain(
                    if global {
                        "可在快捷键中选择系统入口。应用内与系统按键分别校验。"
                    } else {
                        "应用内操作。不会因出现在目录中就向网页或外部客户端开放。"
                    },
                    Tone::Subtle,
                );
                m.explain(
                    format!("{reversible}。{notice}。"),
                    if search::requires_review(id) {
                        Tone::Warn
                    } else {
                        Tone::Subtle
                    },
                );
                if ready.is_ok() {
                    m.action(
                        if search::requires_review(id) {
                            "核对执行对象…"
                        } else {
                            "在此窗口执行"
                        },
                        entry(Op::Execute(i)),
                    )
                } else {
                    m.status("原页面已变化，请从目标网页重新打开", Tone::Warn)
                }
                pin(m, p, Favorite::Command(id.to_owned()));
                m.button("⌘", "分配快捷键", "", at(Sheet::KeyEdit(i)))
            }
            _ => {}
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn each_command_has_a_unique_id_and_metadata() {
        let mut ids = HashSet::new();
        for &(id, label, _, _, _) in CATALOG {
            assert!(ids.insert(id) && !id.is_empty() && !label.is_empty());
            let (scope, reverse, warning) = fact(id);
            assert!(!scope.is_empty() && !reverse.is_empty() && !warning.is_empty());
            assert!(result(&Favorite::Command(id.into())).is_some())
        }
        assert!(result(&Favorite::Command("removed".into())).is_none());
    }
}
