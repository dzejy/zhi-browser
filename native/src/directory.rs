//! Local home directory. Edits operate on the list visible when the editor
//! opened. Nothing is removed on a pointer-down, a cancelled drag or a
//! failed write. No favicon request is made just to paint a link.
use crate::{
    configuration::Receipt,
    geometry::Rect,
    model::*,
    navigation::{self, Category, Link},
    panel::{Panel, Tone},
    prefs::Prefs,
    runtime::Core,
    shell::{Cx, Shell},
    spaces::Way,
    ui::*,
};
use gpui::Window;
use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Move(usize, usize, usize),
    Step(usize, Option<usize>, bool),
    Edit,
    Copy(usize, usize),
    Visit(usize, usize, Way),
    Choose(bool),
    Start,
}
fn act(op: Op) -> Intent {
    Intent::Directory(op)
}
fn content(groups: &[Category], icons: &HashMap<String, String>) -> u64 {
    let mut h = DefaultHasher::new();
    groups.hash(&mut h);
    for item in groups.iter().flat_map(|g| g.links.iter()) {
        icons.get(&item.url).hash(&mut h)
    }
    h.finish()
}
pub fn stamp(p: &Prefs) -> u64 {
    content(&p.categories, &p.icons)
}
pub fn applies(s: &Sheet) -> bool {
    matches!(
        s,
        Sheet::HomeLinks
            | Sheet::Group(_)
            | Sheet::Link(..)
            | Sheet::MoveLink(..)
            | Sheet::Category(_)
            | Sheet::Confirm(
                Confirm::RemoveGroup(_) | Confirm::RemoveLink(..) | Confirm::ResetDirectory
            )
    )
}
#[derive(Clone, Default, Debug, PartialEq, Eq)]
struct List {
    groups: Vec<Category>,
    icons: HashMap<String, String>,
}
impl List {
    fn from(p: &Prefs) -> Self {
        Self {
            groups: p.categories.clone(),
            icons: p.icons.clone(),
        }
    }
    fn stamp(&self) -> u64 {
        content(&self.groups, &self.icons)
    }
    fn shrink(&mut self) {
        let used = self
            .groups
            .iter()
            .flat_map(|g| g.links.iter())
            .map(|v| v.url.as_str())
            .collect::<std::collections::HashSet<_>>();
        self.icons.retain(|s, _| used.contains(s.as_str()))
    }
    fn bytes(&self) -> usize {
        self.groups
            .iter()
            .map(|g| {
                g.name.len()
                    + g.links
                        .iter()
                        .map(|l| l.name.len() + l.url.len() + 48)
                        .sum::<usize>()
            })
            .sum::<usize>()
            + self
                .icons
                .iter()
                .map(|v| v.0.len() + v.1.len() + 48)
                .sum::<usize>()
    }
    fn rename(&mut self, i: usize, name: String) -> Fallible {
        if !navigation::valid_label(&name, 64) {
            return Err("分类名称应为 1 至 64 个可见字符".into());
        }
        if i == usize::MAX {
            if self.groups.len() >= 100 {
                return Err("已达到 100 个分类上限".into());
            }
            self.groups.push(Category {
                name,
                links: vec![],
            })
        } else {
            self.groups.get_mut(i).ok_or("分类已经移除")?.name = name
        }
        Ok(())
    }
    fn save_link(&mut self, i: usize, j: usize, name: String, url: &str, icon: &str) -> Fallible {
        let entry = self.groups.get_mut(i).ok_or("分类已变化")?;
        if !navigation::valid_label(&name, 128) {
            return Err("链接名称应为 1 至 128 字".into());
        }
        if !icon.is_empty()
            && (!navigation::valid_label(icon, 12) || icon.len() > 48 || icon.contains("://"))
        {
            return Err("图标请使用单个表情或简短文字，最多 12 字".into());
        }
        let url = navigation::checked_web(url)?;
        if !persistable_url(&url) {
            return Err("地址中含临时凭据、会话或签名，请先移除再保存".into());
        }
        let link = Link {
            name,
            url: url.clone(),
        };
        if j == usize::MAX {
            if entry.links.len() >= 500 {
                return Err("分类已满，请另建分类".into());
            }
            entry.links.push(link)
        } else {
            *entry.links.get_mut(j).ok_or("原链接已移动")? = link
        }
        if icon.is_empty() {
            self.icons.remove(&url);
        } else {
            self.icons.insert(url, icon.into());
        }
        Ok(())
    }
    fn rearrange(&mut self, i: usize, j: Option<usize>, to: usize, index: usize) -> Fallible {
        if to >= self.groups.len() || i >= self.groups.len() {
            return Err("分类已移除".into());
        }
        if let Some(j) = j {
            if i != to && self.groups[to].links.len() >= 500 {
                return Err("目标分类已满".into());
            }
            if j >= self.groups[i].links.len() {
                return Err("链接已移动".into());
            }
            let item = self.groups[i].links.remove(j);
            let entries = &mut self.groups[to].links;
            entries.insert(index.min(entries.len()), item)
        } else {
            let g = self.groups.remove(i);
            self.groups.insert(to, g);
        }
        Ok(())
    }
    fn step(&mut self, i: usize, j: Option<usize>, forward: bool) -> Fallible {
        let n = j.unwrap_or(i);
        let target = if forward {
            n.saturating_add(1)
        } else {
            n.saturating_sub(1)
        };
        self.rearrange(i, j, if j.is_some() { i } else { target }, target)
    }
}
pub struct History {
    before: List,
    after: u64,
    undo: bool,
}
impl Shell {
    fn directory_commit(
        &mut self,
        c: &mut Core,
        mut list: List,
        undo: bool,
        edits: Vec<(Field, String)>,
        close: bool,
    ) -> Fallible {
        if self.context_tab(&c.b).is_none_or(|t| c.b.private(t.id)) {
            return Err("无痕页不修改个人导航".into());
        }
        let before = List::from(&c.b.prefs);
        list.shrink();
        if list == before {
            return Err("导航没有变化".into());
        }
        let prior = before.stamp();
        let history = History {
            before,
            after: list.stamp(),
            undo,
        };
        let response = Receipt {
            label: if undo {
                "已撤销导航修改"
            } else {
                "导航已保存，可在首页设置撤销"
            },
            close: if close {
                self.stack.last().map(|l| l.since)
            } else {
                None
            },
            edits,
            directory: Some(history),
        };
        c.configure(self.id, response, move |b| {
            if stamp(&b.prefs) != prior {
                return Err("另一窗口已调整首页，未覆盖".into());
            }
            b.prefs.categories = list.groups.clone();
            b.prefs.icons = list.icons.clone();
            Ok(())
        })
    }
    pub fn directory_reply(&mut self, item: History, same_editor: bool) {
        if item.undo {
            self.home.undo.pop();
        } else {
            if self
                .home
                .undo
                .last()
                .is_some_and(|v| v.after != item.before.stamp())
            {
                self.home.undo.clear()
            }
            self.home.undo.push(item);
            while self.home.undo.len() > 1
                && (self.home.undo.len() > 16
                    || self
                        .home
                        .undo
                        .iter()
                        .map(|v| v.before.bytes())
                        .sum::<usize>()
                        > 4 * 1024 * 1024)
            {
                self.home.undo.remove(0);
            }
        }
        self.home.selected = None;
        if same_editor {
            while self
                .stack
                .last()
                .is_some_and(|l| applies(&l.what) && !matches!(l.what, Sheet::HomeLinks))
            {
                self.stack.pop();
            }
        }
        let current = stamp(&self.shared.borrow().b.prefs);
        for layer in self.stack.iter_mut().filter(|l| l.what == Sheet::HomeLinks) {
            layer.stamp = current
        }
    }
    pub fn directory_drop(
        &mut self,
        c: &mut Core,
        original: Vec<Category>,
        from: Intent,
        to: Intent,
    ) -> Fallible {
        if c.b.prefs.categories != original {
            return Err("导航已更新，拖动未覆盖其他编辑".into());
        }
        let mut list = List::from(&c.b.prefs);
        match (from, to) {
            (Intent::Quick(a, b), Intent::Quick(j, k)) => list.rearrange(a, Some(b), j, k)?,
            (Intent::Quick(a, b), Intent::Group(j) | Intent::Show(Sheet::Link(j, usize::MAX))) => {
                list.rearrange(a, Some(b), j, usize::MAX)?
            }
            (
                Intent::Group(a),
                Intent::Group(j) | Intent::Quick(j, _) | Intent::Show(Sheet::Link(j, usize::MAX)),
            ) => list.rearrange(a, None, j, 0)?,
            _ => return Ok(()),
        }
        self.directory_commit(c, list, false, vec![], false)
    }
    pub fn directory_action(
        &mut self,
        c: &mut Core,
        id: Intent,
        r: Rect,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        if id == act(Op::Edit) {
            self.home.editing = !self.home.editing;
            self.stack.clear();
            self.for_shell(w, cx);
            return Ok(());
        }
        if let Intent::Directory(Op::Choose(enabled)) = id {
            return c.configure(
                self.id,
                Receipt {
                    label: "已保存导航打开方式",
                    ..Default::default()
                },
                move |b| {
                    b.prefs.quick_new = enabled;
                    Ok(())
                },
            );
        }
        if let Intent::Directory(Op::Start) = id {
            let path = navigation::checked_web(self.text(Field::Start, cx).trim())?;
            if !persistable_url(&path) {
                return Err("不保存含身份凭据的首页".into());
            }
            let version = c.b.prefs.start.clone();
            return c.configure(
                self.id,
                Receipt {
                    label: "已保存主页地址",
                    ..Default::default()
                },
                move |b| {
                    if b.prefs.start != version {
                        return Err("主页地址已经变化".into());
                    }
                    b.prefs.start = Some(path.clone());
                    Ok(())
                },
            );
        }
        if id == Intent::UndoLinks {
            let old = self.home.undo.last().ok_or("没有可撤销的操作")?;
            if stamp(&c.b.prefs) != old.after {
                return Err("其他窗口已修改导航，保留最新内容".into());
            }
            return self.directory_commit(c, old.before.clone(), true, vec![], false);
        }
        let l = self
            .visible_layer()
            .filter(|l| applies(&l.what))
            .ok_or("导航编辑已关闭")?
            .clone();
        if l.stamp != stamp(&c.b.prefs) {
            return Err("导航列表已被修改。保留输入，返回首页核对后重试".into());
        }
        let mut list = List::from(&c.b.prefs);
        let mut edits = Vec::new();
        let mut value = |f| {
            let text = self.text(f, cx);
            edits.push((f, text.clone()));
            text.trim().to_string()
        };
        match id {
            Intent::GroupSave(i) if l.what == Sheet::Group(i) => {
                list.rename(i, value(Field::Title))?
            }
            Intent::LinkSave(i, j) if l.what == Sheet::Link(i, j) => list.save_link(
                i,
                j,
                value(Field::Title),
                &value(Field::Url),
                &value(Field::Glyph),
            )?,
            Intent::Accept(Confirm::RemoveGroup(i)) => {
                if i >= list.groups.len() {
                    return Err("分类已变化".into());
                }
                list.groups.remove(i);
            }
            Intent::Accept(Confirm::RemoveLink(i, j)) => {
                list.groups
                    .get_mut(i)
                    .filter(|g| j < g.links.len())
                    .ok_or("链接已移动")?
                    .links
                    .remove(j);
            }
            Intent::Accept(Confirm::ResetDirectory) => {
                list = List {
                    groups: navigation::defaults(),
                    icons: HashMap::new(),
                }
            }
            Intent::Directory(Op::Move(i, j, k)) => list.rearrange(i, Some(j), k, usize::MAX)?,
            Intent::Directory(Op::Step(i, j, forward)) => list.step(i, j, forward)?,
            Intent::Directory(op @ (Op::Copy(i, j) | Op::Visit(i, j, _))) => {
                let link = list
                    .groups
                    .get(i)
                    .and_then(|g| g.links.get(j))
                    .ok_or("链接已移除")?;
                return match op {
                    Op::Visit(_, _, Way::Tab) => {
                        self.execute(c, Intent::Navigate(link.url.clone(), true), r, 2, w, cx)
                    }
                    Op::Visit(_, _, way) => {
                        self.begin_reading(c, l.target, &link.url, way, r, w, cx)
                    }
                    _ => self.execute(c, Intent::Copy(link.url.clone()), r, 2, w, cx),
                };
            }
            _ => return Err("请重新选择导航项目".into()),
        }
        self.directory_commit(c, list, false, edits, true)
    }
    pub fn directory_panel(&self, c: &Core, l: &Layer, m: &mut Panel, cx: &Cx) {
        let p = &c.b.prefs;
        if stamp(p) != l.stamp {
            m.explain(
                "其他窗口已更新导航，保留原输入。请返回最新列表核对。",
                Tone::Warn,
            )
        }
        match l.what {
            Sheet::HomeLinks => {
                m.explain(
                    "在首页直接拖动标题或链接排序，也能逐项选择编辑与移动。按 Esc 取消拖动。",
                    Tone::Subtle,
                );
                m.keys([
                    ("＋ 新建分类", Intent::Show(Sheet::Group(usize::MAX)), true),
                    ("直接整理", act(Op::Edit), false),
                ]);
                for (i, g) in p.categories.iter().enumerate() {
                    m.button(
                        "▤",
                        &g.name,
                        format!("{} 项", g.links.len()),
                        Intent::Group(i),
                    )
                }
                if !self.home.undo.is_empty() {
                    m.key("撤销上一次导航修改", Intent::UndoLinks)
                }
                m.line();
                m.danger(
                    "恢复出厂导航…",
                    Intent::Show(Sheet::Confirm(Confirm::ResetDirectory)),
                )
            }
            Sheet::Category(i) => {
                if let Some(g) = p.categories.get(i) {
                    m.title = g.name.clone();
                    m.keys([
                        ("编辑分类", Intent::Show(Sheet::Group(i)), false),
                        ("添加链接", Intent::Show(Sheet::Link(i, usize::MAX)), true),
                    ]);
                    for (j, link) in g.links.iter().enumerate() {
                        m.button(
                            p.icons.get(&link.url).map_or("◇", String::as_str),
                            &link.name,
                            navigation::host(&link.url),
                            Intent::Show(Sheet::Link(i, j)),
                        )
                    }
                    if g.links.is_empty() {
                        m.label("分类为空，添加第一条链接")
                    }
                } else {
                    m.status("分类已移除", Tone::Warn)
                }
            }
            Sheet::Group(i) => {
                m.input(Field::Title);
                m.action("保存分类", Intent::GroupSave(i));
                if i < p.categories.len() {
                    m.keys([
                        ("上移", act(Op::Step(i, None, false)), false),
                        ("下移", act(Op::Step(i, None, true)), false),
                    ]);
                    m.danger(
                        "删除整个分类…",
                        Intent::Show(Sheet::Confirm(Confirm::RemoveGroup(i))),
                    )
                }
            }
            Sheet::Link(i, j) => {
                let old = p.categories.get(i).and_then(|v| v.links.get(j));
                if j != usize::MAX && old.is_none() {
                    m.status("原链接已移除", Tone::Warn)
                }
                m.input(Field::Title);
                m.input(Field::Url);
                m.input(Field::Glyph);
                m.label("相同网址共用本机图标。留空只显示名称。");
                let url = self.text(Field::Url, cx);
                if !url.is_empty() && navigation::checked_web(url.trim()).is_err() {
                    m.status("请填写不含账号密码的 HTTP(S) 网址", Tone::Warn)
                }
                m.action("保存链接", Intent::LinkSave(i, j));
                if let Some(old) = old {
                    m.section("已保存的链接");
                    m.label(navigation::host(&old.url));
                    m.keys([
                        ("新标签", act(Op::Visit(i, j, Way::Tab)), false),
                        ("预览", act(Op::Visit(i, j, Way::Peek)), false),
                        ("小窗", act(Op::Visit(i, j, Way::Little)), false),
                    ]);
                    m.keys([
                        ("复制网址", act(Op::Copy(i, j)), false),
                        ("移动到…", Intent::Show(Sheet::MoveLink(i, j)), false),
                    ]);
                    m.keys([
                        ("前移", act(Op::Step(i, Some(j), false)), false),
                        ("后移", act(Op::Step(i, Some(j), true)), false),
                    ]);
                    m.danger(
                        "删除链接…",
                        Intent::Show(Sheet::Confirm(Confirm::RemoveLink(i, j))),
                    )
                }
            }
            Sheet::MoveLink(i, j) => {
                for (n, g) in p.categories.iter().enumerate().filter(|(n, _)| *n != i) {
                    m.button(
                        "→",
                        &g.name,
                        format!("{} 项", g.links.len()),
                        act(Op::Move(i, j, n)),
                    )
                }
                if p.categories.len() < 2 {
                    m.label("请先另建分类")
                }
            }
            _ => {}
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn moving_empty_and_deleting_preserves_the_other_icons() {
        let mut list = List::from(&Prefs::default());
        let n = list.groups.len();
        let first = list.groups[0].links[0].clone();
        let original = list.stamp();
        list.rename(usize::MAX, "新的".into()).unwrap();
        list.rearrange(0, Some(0), n, usize::MAX).unwrap();
        assert_eq!(list.groups[n].links[0], first);
        list.save_link(n, 0, "个人链接".into(), "https://example.test/", "🔭")
            .unwrap();
        assert_eq!(list.icons["https://example.test/"], "🔭");
        assert!(
            list.save_link(n, 0, "错误".into(), "https://name:pw@example.test/", "")
                .is_err()
        );
        list.rearrange(n, None, 0, 0).unwrap();
        assert_eq!(list.groups[0].name, "新的");
        list.groups.remove(0);
        list.shrink();
        assert!(list.icons.is_empty());
        list.groups[0].links.insert(0, first);
        assert_eq!(original, list.stamp())
    }
    #[test]
    fn drag_and_keyboard_steps_are_bounded() {
        let mut list = List::default();
        for i in 0..100 {
            list.rename(usize::MAX, format!("分类 {i}")).unwrap()
        }
        assert!(list.rename(usize::MAX, "越界".into()).is_err());
        assert!(list.step(99, None, true).is_err());
        for i in 0..500 {
            list.save_link(
                0,
                usize::MAX,
                format!("标题 {i}"),
                "https://example.org/",
                "",
            )
            .unwrap()
        }
        list.save_link(1, usize::MAX, "另一个".into(), "https://example.net/", "")
            .unwrap();
        let prior = list.clone();
        assert!(list.rearrange(1, Some(0), 0, 0).is_err());
        assert_eq!(list, prior);
        list.rearrange(0, Some(0), 0, usize::MAX).unwrap();
        assert_eq!(list.groups[0].links.last().unwrap().name, "标题 0")
    }
}
