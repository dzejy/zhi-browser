use super::*;
use crate::{configuration::Receipt, navigation::Link};
use std::hash::{DefaultHasher, Hash, Hasher};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Editor {
    Manage,
    Entry(bool, Option<usize>),
    Remove(bool, usize),
    Endpoint,
    Default(bool),
}
impl Editor {
    pub fn name(self) -> &'static str {
        match self {
            Self::Manage => "引擎和快捷词",
            Self::Entry(true, _) => "自定义搜索引擎",
            Self::Entry(false, _) => "自定义快捷词",
            Self::Remove(..) => "移除前核对",
            Self::Endpoint => "联网建议",
            Self::Default(true) => "工作区搜索引擎",
            Self::Default(false) => "全局搜索引擎",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edit {
    Choose(bool, usize),
    Follow,
    Save,
    Remove,
    Online(bool),
    Restart,
}
fn go(v: Editor) -> Intent {
    Intent::Show(Sheet::Catalog(v))
}
fn edit(v: Edit) -> Intent {
    intent(Op::Catalog(v))
}
pub(super) fn stamp(b: &Browser, ws: Id) -> u64 {
    let mut h = DefaultHasher::new();
    let p = &b.prefs;
    p.engine.hash(&mut h);
    p.lookup.hash(&mut h);
    p.engines.hash(&mut h);
    p.aliases.hash(&mut h);
    b.space(ws).and_then(|s| s.engine.as_ref()).hash(&mut h);
    h.finish()
}
fn entries(b: &Browser, engine: bool) -> &[Link] {
    if engine {
        &b.prefs.engines
    } else {
        &b.prefs.aliases
    }
}
fn fixed(l: &Link) -> bool {
    navigation::builtins()
        .iter()
        .any(|v| v.name.eq_ignore_ascii_case(&l.name))
}
fn set_entry(b: &mut Browser, engine: bool, i: Option<usize>, value: Option<Link>) -> Fallible {
    let original = i
        .map(|index| {
            entries(b, engine)
                .get(index)
                .cloned()
                .ok_or("该快捷词或引擎已移除")
        })
        .transpose()?;
    if !engine && original.as_ref().is_some_and(fixed) {
        return Err("内置快捷词保持原意，可添加别的名称".into());
    }
    if let Some(l) = &value {
        if !navigation::valid_entry(l, engine) {
            return Err(if engine{"名称需为 1 至 36 字。用不含凭据的 HTTP(S) 搜索网址，在主机后加入一个 %s。"}
                else{"快捷词需为 1 至 36 字，不含空白、保留指令或特殊前缀。网址用 HTTP(S)、内部页面或带 %s 的搜索模板。"}.into());
        }
        if entries(b, engine)
            .iter()
            .enumerate()
            .any(|(k, v)| Some(k) != i && v.name.eq_ignore_ascii_case(&l.name))
            || engine
                && ENGINES
                    .iter()
                    .any(|(name, _)| name.eq_ignore_ascii_case(&l.name))
        {
            return Err("名称冲突，未更改原指令。请使用其他名称".into());
        }
        if Some(l) == original.as_ref() {
            return Err("尚未修改".into());
        }
    }
    if let Some(old) = &original
        && engine
    {
        let global = b.prefs.engine == ENGINES.len() + i.unwrap();
        let used = b
            .workspaces
            .iter()
            .chain(b.recycled.iter().map(|v| &v.workspace))
            .any(|w| w.engine.as_ref() == Some(old));
        if value.is_none() && (global || used) {
            return Err("此引擎仍用于全局、某个工作区或回收区。请先更换默认引擎".into());
        }
        if let Some(new) = &value {
            for w in b
                .workspaces
                .iter_mut()
                .chain(b.recycled.iter_mut().map(|v| &mut v.workspace))
            {
                if w.engine.as_ref() == Some(old) {
                    w.engine = Some(new.clone())
                }
            }
        }
    }
    let items = if engine {
        &mut b.prefs.engines
    } else {
        &mut b.prefs.aliases
    };
    match (i, value) {
        (Some(i), Some(v)) => items[i] = v,
        (None, Some(v)) => {
            if items.len() >= if engine { 96 } else { 480 } {
                return Err("已达到自定义项目上限".into());
            }
            items.push(v)
        }
        (Some(i), None) => {
            items.remove(i);
            if engine && b.prefs.engine > ENGINES.len() + i {
                b.prefs.engine -= 1
            }
        }
        _ => return Err("请重新选择项目".into()),
    }
    Ok(())
}
impl Shell {
    pub fn refresh_catalog(&mut self, c: &Core) {
        for layer in self
            .stack
            .iter_mut()
            .filter(|l| matches!(l.what, Sheet::Engine | Sheet::Catalog(Editor::Manage)))
        {
            layer.stamp = stamp(&c.b, layer.target.workspace)
        }
    }
    pub fn catalog_open(
        &mut self,
        c: &Core,
        l: &mut Layer,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible<Option<Field>> {
        let ws = l.target.workspace;
        l.stamp = stamp(&c.b, ws);
        if let Some(old) = self
            .stack
            .last()
            .filter(|old| matches!(old.what, Sheet::Catalog(_) | Sheet::Engine))
            && old.stamp != l.stamp
            && !matches!(l.what, Sheet::Engine | Sheet::Catalog(Editor::Manage))
        {
            return Err("另一窗口已更新列表，请先刷新再选".into());
        }
        match l.what {
            Sheet::Catalog(Editor::Entry(engine, i)) => {
                let row = i
                    .map(|k| entries(&c.b, engine).get(k).ok_or("该条目已移除"))
                    .transpose()?;
                self.set(Field::Alias, row.map_or("", |v| v.name.as_str()), w, cx);
                self.set(Field::Engine, row.map_or("", |v| v.url.as_str()), w, cx);
                Ok(Some(Field::Alias))
            }
            Sheet::Catalog(Editor::Endpoint) => {
                self.set(
                    Field::Engine,
                    c.b.prefs.lookup.endpoint.as_deref().unwrap_or(""),
                    w,
                    cx,
                );
                Ok(Some(Field::Engine))
            }
            _ => Ok(None),
        }
    }
    pub fn catalog_panel(&self, c: &Core, l: &Layer, m: &mut Panel, cx: &Cx) {
        let b = &c.b;
        let p = &b.prefs;
        let ws = l.target.workspace;
        let Some(space) = b.space(ws) else {
            m.status("原工作区已移除", Tone::Warn);
            return;
        };
        let (selected, current, _) = b.engine(ws);
        let local = space.engine.is_some();
        let global = p.engines().nth(p.engine).map_or("", |v| v.0);
        if l.stamp != stamp(b, ws) {
            m.explain(
                "其他窗口更新了搜索配置。请核对后重新编辑，未覆盖新配置。",
                Tone::Warn,
            );
            m.key("返回最新列表", edit(Edit::Restart));
            if !matches!(l.what, Sheet::Catalog(Editor::Entry(..) | Editor::Endpoint)) {
                return;
            }
        }
        match l.what {
            Sheet::Engine | Sheet::Catalog(Editor::Default(_)) => {
                let here = if let Sheet::Catalog(Editor::Default(v)) = l.what {
                    v
                } else {
                    local
                };
                m.label(if here {
                    format!("仅用于「{}」", space.name)
                } else {
                    "全局默认 · 其余工作区跟随".into()
                });
                let pos = if here { selected } else { p.engine };
                for (i, (s, _)) in p.engines().enumerate() {
                    m.button(
                        if i == pos { "✓" } else { "·" },
                        s,
                        if i == pos { "当前" } else { "" },
                        if l.what == Sheet::Engine {
                            Intent::Engine(i)
                        } else {
                            edit(Edit::Choose(here, i))
                        },
                    )
                }
                if l.what == Sheet::Engine {
                    m.line();
                    if local {
                        m.key("跟随全局引擎", edit(Edit::Follow))
                    }
                    m.button(
                        "◇",
                        if here {
                            "改全局默认值"
                        } else {
                            "仅用于这个工作区"
                        },
                        "",
                        go(Editor::Default(!here)),
                    );
                    m.button("⚙", "引擎和快捷词", "管理", go(Editor::Manage))
                }
            }
            Sheet::Catalog(Editor::Manage) => {
                m.button("◎", "全局默认", global, go(Editor::Default(false)));
                m.button(
                    "◇",
                    format!(
                        "{} · {}",
                        space.name,
                        if local {
                            "单独设置"
                        } else {
                            "跟随全局"
                        }
                    ),
                    current,
                    go(Editor::Default(true)),
                );
                if local {
                    m.key("此工作区改回跟随全局", edit(Edit::Follow))
                }
                m.button(
                    "⤴",
                    "联网建议",
                    if p.lookup.endpoint.is_some() {
                        "已开启"
                    } else {
                        "关闭"
                    },
                    go(Editor::Endpoint),
                );
                m.section("自定义搜索引擎");
                m.key("＋ 添加搜索引擎", go(Editor::Entry(true, None)));
                for (i, v) in p.engines.iter().enumerate() {
                    m.button(
                        "◎",
                        &v.name,
                        navigation::host(&v.url),
                        go(Editor::Entry(true, Some(i))),
                    )
                }
                m.section("快捷词");
                m.explain("用 /gh 打开 GitHub，用 /ghs 关键词 或 gh 关键词 搜索。自定义固定网址只接受 /词名，不接受额外参数。",Tone::Subtle);
                m.key("＋ 添加快捷词", go(Editor::Entry(false, None)));
                for (i, l) in p.aliases.iter().enumerate().filter(|(_, v)| !fixed(v)) {
                    let label = if l.url.contains("%s") {
                        "搜索"
                    } else {
                        "打开"
                    };
                    m.button(
                        "↗",
                        format!("/{}", l.name),
                        label,
                        go(Editor::Entry(false, Some(i))),
                    )
                }
                m.section("保留的旧指令");
                for l in p.aliases.iter().filter(|v| fixed(v)) {
                    m.label(format!(
                        "/{}     搜索  {}",
                        l.name,
                        navigation::host(&l.url)
                    ))
                }
                m.explain("/bm 书签    /hs 历史    /dl 下载    /all 全部工具    /st 设置    /th 主题    /kb 快捷键",Tone::Normal)
            }
            Sheet::Catalog(Editor::Endpoint) => {
                m.explain("仅对首页与独立搜索框生效。停顿 350 毫秒后，将合适的输入经当前环境已核验的线路发送到下列 OpenSearch 服务。服务端能看到这些输入和出口地址。",Tone::Normal);
                m.explain("地址栏、命令框、桌面选区和无痕不发送。禁用重定向，不带网页 Cookie。服务中断时只显示本机结果。",Tone::Subtle);
                m.label("HTTPS 地址 · 一个 %s 代表搜索词");
                m.input(Field::Engine);
                let u = self.text(Field::Engine, cx);
                if valid_endpoint(u.trim()) {
                    m.status(
                        format!("接收方  {}", navigation::host(u.trim())),
                        Tone::Warn,
                    )
                } else if !u.is_empty() {
                    m.status("请核对网址、搜索位置和凭据", Tone::Warn)
                }
                if p.lookup.endpoint.is_some() {
                    m.key("停用并忘记端点", edit(Edit::Online(false)))
                }
                m.key("同意发送输入并启用", edit(Edit::Online(true)))
            }
            Sheet::Catalog(Editor::Entry(engine, index)) => {
                m.label(if engine {
                    "名称"
                } else {
                    "快捷词 · 不含开头的 /"
                });
                m.input(Field::Alias);
                m.label(if engine {
                    "搜索网址 · 用 %s 代替关键词"
                } else {
                    "固定网址、内部页面或含 %s 的搜索模板"
                });
                m.input(Field::Engine);
                let entry = Link {
                    name: self.text(Field::Alias, cx).trim().into(),
                    url: self.text(Field::Engine, cx).trim().into(),
                };
                if navigation::valid_entry(&entry, engine) {
                    let test = if entry.url.contains("%s") {
                        navigation::search(&entry.url, "中文 示例").unwrap_or_default()
                    } else {
                        entry.url.clone()
                    };
                    m.explain(format!("本机预览  {test}"), Tone::Subtle)
                } else if !entry.url.is_empty() {
                    m.status("请检查名称、网址格式与 %s 的位置", Tone::Warn)
                }
                if let Some(i) = index {
                    if engine {
                        m.explain("使用这个引擎的工作区会同时更新。", Tone::Warn)
                    }
                    m.danger("移除…", go(Editor::Remove(engine, i)))
                }
                m.action("保存", edit(Edit::Save))
            }
            Sheet::Catalog(Editor::Remove(kind, index)) => {
                if let Some(v) = entries(b, kind).get(index) {
                    m.explain(
                        format!("移除「{}」及其入口。其他引擎与快捷词不变。", v.name),
                        Tone::Warn,
                    );
                    m.keys([
                        ("返回", Intent::Dismiss, true),
                        ("确认移除", edit(Edit::Remove), false),
                    ])
                }
            }
            _ => {}
        }
    }
    pub fn catalog_action(
        &mut self,
        c: &mut Core,
        op: Edit,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let l = self.visible_layer().ok_or("原面板已关闭")?.clone();
        let ws = l.target.workspace;
        if matches!(op, Edit::Restart) {
            while self
                .stack
                .last()
                .is_some_and(|v| matches!(v.what,Sheet::Catalog(t) if t!=Editor::Manage))
            {
                self.stack.pop();
            }
            self.refresh_catalog(c);
            self.for_shell(w, cx);
            return Ok(());
        }
        let token = stamp(&c.b, ws);
        if l.stamp != token {
            return Err("原项目变化，请核对最新列表后重试".into());
        }
        if c.b.resolve(l.target).is_err() || c.b.private(l.target.tab) {
            return Err("请在原来的普通页面修改搜索设置".into());
        }
        let mut reply = Receipt {
            label: "已保存搜索配置",
            close: Some(l.since),
            ..Default::default()
        };
        let name = self.text(Field::Alias, cx);
        let url = self.text(Field::Engine, cx);
        match op {
            Edit::Save => {
                reply.edits = vec![(Field::Alias, name.clone()), (Field::Engine, url.clone())]
            }
            Edit::Online(active) => {
                if active && !valid_endpoint(url.trim()) {
                    return Err("请使用不含凭据且只含一个 %s 的 HTTPS 建议地址".into());
                }
                reply.edits.push((Field::Engine, url.clone()));
            }
            Edit::Remove => reply.label = "已移除",
            Edit::Follow if l.what == Sheet::Catalog(Editor::Manage) => reply.close = None,
            Edit::Choose(_, i) if i == c.b.engine(ws).0 && l.what == Sheet::Engine => {
                self.stack.pop();
                if let Some(f) = l.source {
                    self.focus_field(f, false, w, cx)
                } else {
                    self.for_shell(w, cx)
                }
                return Ok(());
            }
            _ => {}
        }
        let entry = Link {
            name: name.trim().to_string(),
            url: url.trim().to_string(),
        };
        let what = l.what;
        c.configure(self.id, reply, move |b| {
            if b.space(ws).is_none() || stamp(b, ws) != token {
                return Err("工作区或引擎列表已变化".into());
            }
            match op {
                Edit::Choose(here, i) => {
                    let link = b
                        .prefs
                        .engines()
                        .nth(i)
                        .map(|(n, u)| Link {
                            name: n.into(),
                            url: u.into(),
                        })
                        .ok_or("原搜索引擎不存在")?;
                    if here {
                        b.space_mut(ws).unwrap().engine = Some(link)
                    } else {
                        b.prefs.engine = i
                    }
                }
                Edit::Follow => b.space_mut(ws).unwrap().engine = None,
                Edit::Save => {
                    if let Sheet::Catalog(Editor::Entry(engine, i)) = what {
                        set_entry(b, engine, i, Some(entry.clone()))?
                    } else {
                        return Err("保存来源已变化".into());
                    }
                }
                Edit::Remove => {
                    if let Sheet::Catalog(Editor::Remove(engine, i)) = what {
                        set_entry(b, engine, Some(i), None)?
                    } else {
                        return Err("移除来源已变化".into());
                    }
                }
                Edit::Online(active) => b.prefs.lookup.endpoint = active.then(|| entry.url.clone()),
                _ => return Err("没有可保存的设置".into()),
            }
            Ok(())
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn engine(name: &str) -> Link {
        Link {
            name: name.into(),
            url: format!("https://example.org/{name}?q=%s"),
        }
    }
    #[test]
    fn overrides_stay_stable_and_not_bound_to_list_positions() {
        let mut b = Browser::default();
        let ws = b.active;
        let before = stamp(&b, ws);
        set_entry(&mut b, true, None, Some(engine("a"))).unwrap();
        set_entry(&mut b, true, None, Some(engine("b"))).unwrap();
        b.space_mut(ws).unwrap().engine = Some(engine("b"));
        assert_eq!(b.engine(ws).0, ENGINES.len() + 1);
        set_entry(&mut b, true, Some(0), None).unwrap();
        assert_eq!(b.engine(ws).1, "b");
        assert_eq!(b.engine(ws).0, ENGINES.len());
        assert!(set_entry(&mut b, true, Some(0), None).is_err());
        set_entry(&mut b, true, Some(0), Some(engine("资料"))).unwrap();
        assert_eq!(b.engine(ws).1, "资料");
        assert_ne!(before, stamp(&b, ws));
        assert!(b.prefs.catalog_valid());
        let copy = Browser::parse(&serde_json::to_string(&b.snapshot()).unwrap()).unwrap();
        assert_eq!(copy.engine(ws), b.engine(ws));
    }
    #[test]
    fn protected_literals_and_template_hosts() {
        let mut b = Browser::default();
        for entry in [
            engine("gh"),
            engine("GH"),
            engine("DL"),
            engine("two words"),
            engine("a/"),
            engine("@cmd"),
        ] {
            assert!(set_entry(&mut b, false, None, Some(entry)).is_err())
        }
        let gh = b.prefs.aliases.iter().position(|v| v.name == "gh").unwrap();
        assert!(set_entry(&mut b, false, Some(gh), None).is_err());
        for url in [
            "https://%s.example.net/",
            "https:///%s.example.net/",
            "https://a.example/?q=%s#%s",
            "https://a.test/?token=t&q=%s",
            "javascript:%s",
        ] {
            assert!(
                !navigation::valid_entry(
                    &Link {
                        name: "测试".into(),
                        url: url.into()
                    },
                    true
                ),
                "{url}"
            )
        }
        set_entry(
            &mut b,
            false,
            None,
            Some(Link {
                name: "主".into(),
                url: "zhi://settings".into(),
            }),
        )
        .unwrap();
        let resolve = |s| navigation::classify(s, b.engine(b.active).2, &b.prefs.aliases);
        assert_eq!(resolve("/主").unwrap(), "zhi://settings");
        assert!(resolve("/主 关键词").is_err());
        assert!(
            resolve("主 关键词")
                .unwrap()
                .starts_with("https://www.baidu.com/")
        );
    }
}
