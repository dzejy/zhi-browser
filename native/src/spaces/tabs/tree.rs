use zhi_data::Scope;
// Group keys carry scope, not translated or truncated captions.
use super::*;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Branch {
    pub ws: Id,
    pub env: Id,
    pub tier: Tier,
    pub path: String,
    pub origin: Option<Id>,
}
impl Branch {
    fn of(t: &Tab, b: &Browser) -> Self {
        let origin = if t.tier == Tier::Today && t.folder.is_empty() {
            t.source
                .filter(|&id| {
                    b.tab(id).is_some_and(|p| {
                        p.scope() == t.scope() && p.transient.is_none() && !p.internal()
                    })
                })
                .or(t.island)
        } else {
            None
        };
        Self {
            ws: t.workspace,
            env: t.environment,
            tier: t.tier,
            path: t.folder.clone(),
            origin,
        }
    }
    pub fn key(&self) -> String {
        format!(
            "{:?}/{}/{}/{}",
            self.tier,
            self.env,
            self.origin.unwrap_or(0),
            self.path
        )
    }
    pub fn owns(&self, t: &Tab, b: &Browser) -> bool {
        if t.workspace != self.ws
            || t.tier != self.tier
            || self.env != t.environment
            || t.transient.is_some()
        {
            return false;
        }
        if self.path.is_empty() {
            return *self == Self::of(t, b);
        }
        under(&t.folder, &self.path)
    }
    fn caption(&self, b: &Browser) -> String {
        if !self.path.is_empty() {
            return self.path.rsplit('/').next().unwrap_or_default().to_owned();
        }
        if let Some(id) = self.origin {
            let title = b
                .tab(id)
                .filter(|p| {
                    p.workspace == self.ws
                        && p.environment == self.env
                        && !p.internal()
                        && p.transient.is_none()
                })
                .map(|p| p.display().chars().take(28).collect::<String>())
                .unwrap_or_else(|| "已关闭来源".into());
            return format!("来源 {id} · {title}");
        }
        match self.tier {
            Tier::Today => "直接访问",
            Tier::Favorite => "常驻应用",
            Tier::Pinned => "未分组",
        }
        .into()
    }
    pub fn glyph(&self, b: &Browser) -> String {
        b.space(self.ws)
            .and_then(|ws| ws.folder_icons.get(&self.key()))
            .cloned()
            .unwrap_or_default()
    }
    pub fn rename(&self, b: &mut Browser, raw: &str, glyph: &str) -> Fallible<usize> {
        if self.path.is_empty()
            || b.scope_private(Scope {
                workspace: self.ws,
                environment: self.env,
            })
        {
            return Err("只可调整普通文件夹".into());
        }
        let path = folder(raw)?;
        if path.is_empty() || path != self.path && under(&path, &self.path) {
            return Err("请填写有效路径，不能移到自身下方".into());
        }
        let mut edits = vec![];
        for t in b
            .in_space(self.ws)
            .filter(|t| t.tier == self.tier && t.environment == self.env)
        {
            if self.owns(t, b) {
                let next = folder(&format!("{}{}", path, &t.folder[self.path.len()..]))?;
                edits.push((t.id, next));
            } else if under(&t.folder, &path) {
                return Err("已有同名目录，请修改名称。原分组未变".into());
            }
        }
        if edits.is_empty() {
            return Err("目录内容已变，请重新打开".into());
        }
        let old = self.key();
        let next = Self {
            path,
            ..self.clone()
        }
        .key();
        let w = b.space_mut(self.ws).ok_or("原工作区已关闭")?;
        if next != old {
            w.folder_icons.retain(|key, _| !under(key, &next));
            let icons = std::mem::take(&mut w.folder_icons);
            for (k, v) in icons {
                let k = if under(&k, &old) {
                    format!("{next}{}", &k[old.len()..])
                } else {
                    k
                };
                w.folder_icons.insert(k, v);
            }
            w.folder_order.retain(|k| !under(k, &next));
            for k in &mut w.folder_order {
                if under(k, &old) {
                    *k = format!("{next}{}", &k[old.len()..]);
                }
            }
        }
        let glyph: String = glyph
            .trim()
            .chars()
            .filter(|v| !v.is_control())
            .take(2)
            .collect();
        if glyph.is_empty() {
            w.folder_icons.remove(&next);
        } else {
            w.folder_icons.insert(next, glyph);
        }
        for (id, next) in &edits {
            b.tab_mut(*id).unwrap().folder = next.clone();
        }
        Ok(edits.len())
    }
}
fn under(path: &str, root: &str) -> bool {
    path == root
        || path
            .strip_prefix(root)
            .is_some_and(|rest| rest.starts_with('/'))
}
#[derive(Default)]
struct Node<'a> {
    rows: Vec<&'a Tab>,
    children: Vec<(Branch, Node<'a>)>,
    total: usize,
}
impl<'a> Node<'a> {
    fn insert(&mut self, g: Branch, t: &'a Tab) {
        let mut node = self;
        let mut key = g.clone();
        key.path.clear();
        for part in g.path.split('/').take(6) {
            if !key.path.is_empty() {
                key.path.push('/')
            }
            key.path.push_str(part);
            let pos = node
                .children
                .iter()
                .position(|v| v.0 == key)
                .unwrap_or_else(|| {
                    node.children.push((key.clone(), Node::default()));
                    node.children.len() - 1
                });
            node = &mut node.children[pos].1;
            node.total += 1;
        }
        node.rows.push(t);
    }
    fn draw(
        &mut self,
        shell: &Shell,
        c: &Core,
        m: &mut Panel,
        query: &str,
        private: bool,
        depth: usize,
    ) {
        let Some(ws) = c.b.space(shell.ws) else {
            return;
        };
        let lumen = c.b.prefs.style == crate::prefs::Style::Lumen;
        self.children.sort_by_key(|(g, _)| {
            ws.folder_order
                .iter()
                .position(|k| *k == g.key())
                .unwrap_or(usize::MAX)
        });
        for (i, (g, node)) in self.children.iter_mut().enumerate() {
            let id = g.key();
            let closed =
                query.is_empty() && shell.surfaces.collapse.contains(&(shell.ws, id.clone()));
            let prefix = if lumen {
                "  └ ".repeat(depth)
            } else {
                format!("{}{:02}  ", "    ".repeat(depth), i + 1)
            };
            let icon = g.glyph(&c.b);
            let title = format!("{prefix}{icon}{}", g.caption(&c.b));
            m.button(
                if closed { "▸" } else { "▾" },
                title,
                format!("{} 页", node.total),
                group(GroupOp::Fold(id)),
            );
            if !closed {
                shell.tab_rows(c, m, &node.rows, false);
                node.draw(shell, c, m, query, private, depth + 1);
                if !private && query.is_empty() {
                    m.key(
                        if g.path.is_empty() {
                            "整组操作…"
                        } else {
                            "管理文件夹与子页…"
                        },
                        open(TabSection::Folder(g.clone())),
                    );
                }
            }
        }
    }
}
impl Shell {
    pub(super) fn folder_tree(
        &self,
        c: &Core,
        m: &mut Panel,
        l: &Layer,
        query: &str,
        private: bool,
    ) {
        let b = &c.b;
        let Some(ws) = b.space(self.ws) else { return };
        if !private {
            if !query.is_empty() {
                if ws.smart.iter().any(|v| v == query) {
                    m.key(
                        "取消保存此动态文件夹",
                        group(GroupOp::Smart(query.to_owned(), false)),
                    );
                } else {
                    m.key(
                        "保存搜索为动态文件夹",
                        group(GroupOp::Smart(query.to_owned(), true)),
                    );
                }
            } else {
                let scope = Scope {
                    workspace: self.ws,
                    environment: l.target.environment,
                };
                let mut pulls = std::collections::BTreeMap::new();
                let mut agents = vec![];
                for t in b.in_space(self.ws).filter(|t| {
                    t.scope() == scope
                        && !b.private(t.id)
                        && !t.act.restricted
                        && t.transient.is_none()
                }) {
                    if let Some(key) = pull_request(&t.url)
                        && !ws
                            .reviewed_pr
                            .iter()
                            .any(|(env, p)| *env == scope.environment && *p == key)
                    {
                        pulls.entry(key).or_insert(t);
                    }
                    if c.control.active(t.id) {
                        agents.push(t)
                    }
                }
                let done = ws
                    .reviewed_pr
                    .iter()
                    .filter(|(env, _)| *env == scope.environment)
                    .collect::<Vec<_>>();
                if !pulls.is_empty() || !done.is_empty() {
                    m.section(format!("GitHub · 待阅 {}", pulls.len()));
                    m.label("仅来自本身份已打开的 PR，本机标记不提交评审");
                    for (key, t) in pulls {
                        m.button("↗", &key, "当前标签", group(GroupOp::Jump(t.id)));
                        m.key(
                            "在本机标为已阅",
                            group(GroupOp::ReviewPull(t.target(), key, true)),
                        );
                    }
                    for (_, key) in done.into_iter().take(5) {
                        m.button(
                            "✓",
                            key,
                            "撤销已阅",
                            group(GroupOp::ReviewPull(l.target, key.clone(), false)),
                        );
                    }
                }
                if !agents.is_empty() {
                    m.section("进行中的 Agent 协作");
                    for t in agents {
                        m.button(
                            "◉",
                            t.display(),
                            "核对与取回",
                            Intent::Lab(crate::lab::LabAction::Agent(
                                crate::control::Choice::Here(t.target()),
                            )),
                        )
                    }
                }
                let watches = c.attention_watches(scope);
                if !watches.is_empty() {
                    m.section(format!("关注的网站 · {} 项变化", watches.len()));
                    for name in watches {
                        m.button("↗", name, "任务中心", Intent::Tool(Tool::Tasks))
                    }
                }
                if !ws.smart.is_empty() {
                    m.section("动态文件夹");
                }
                for q in &ws.smart {
                    let count = b
                        .in_space(self.ws)
                        .filter(|t| !b.private(t.id) && matches_query(t, q))
                        .count();
                    m.button(
                        "⌕",
                        q,
                        format!("{count} 页"),
                        group(GroupOp::Filter(q.clone())),
                    );
                }
            }
        }
        for (caption, tier) in [
            ("常驻", Tier::Favorite),
            ("固定", Tier::Pinned),
            ("今天", Tier::Today),
        ] {
            let mut tree = Node::default();
            for t in b.in_space(self.ws).filter(|t| {
                t.tier == tier
                    && b.private(t.id) == private
                    && (!private || t.environment == l.target.environment)
                    && matches_query(t, query)
            }) {
                tree.insert(Branch::of(t, b), t);
            }
            if !tree.children.is_empty() {
                m.section(caption);
                tree.draw(self, c, m, query, private, 0);
            }
        }
    }
}
pub(super) fn pull_request(raw: &str) -> Option<String> {
    let url = url::Url::parse(raw).ok()?;
    if url.scheme() != "https"
        || url.host_str() != Some("github.com")
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    let mut parts = url.path_segments()?;
    let org = parts.next()?;
    let repo = parts.next()?;
    if parts.next()? != "pull"
        || [org, repo].into_iter().any(|v| {
            v.is_empty()
                || v.len() > 100
                || !v
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        })
    {
        return None;
    }
    let n = parts.next()?.parse::<u64>().ok()?;
    (n != 0).then(|| format!("{org}/{repo} #{n}").to_ascii_lowercase())
}
fn matches_query(t: &Tab, q: &str) -> bool {
    q.is_empty()
        || format!("{} {} {}", t.display(), t.url, t.folder)
            .to_lowercase()
            .contains(q)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pull_sources_are_scoped_and_strip_private_parts() {
        assert_eq!(
            pull_request("https://github.com/Owner/Repo/pull/456/files?query=hidden").as_deref(),
            Some("owner/repo #456")
        );
        for u in [
            "https://github.com.test/a/b/pull/1",
            "https://a@github.com/a/b/pull/1",
            "http://github.com/a/b/pull/1",
            "https://github.com/a/b/issues/1",
            "https://github.com/a/b/pull/0",
        ] {
            assert!(pull_request(u).is_none())
        }
    }
    #[test]
    fn islands_ignore_caption_and_survive_reopen() {
        let mut b = Browser::default();
        let mut children = vec![];
        for i in 0..2 {
            let id = b
                .open(1, "https://same.test/first", None, false, true)
                .unwrap();
            b.tab_mut(id).unwrap().title = "同标题".repeat(15);
            for j in 0..2 {
                children.push(
                    b.open(
                        1,
                        &format!("https://same.test/{i}/{j}"),
                        Some(id),
                        false,
                        false,
                    )
                    .unwrap(),
                );
            }
        }
        let branch = Branch::of(b.tab(children[0]).unwrap(), &b);
        let group = |b: &Browser| {
            b.in_space(1)
                .filter(|t| branch.owns(t, b))
                .map(|t| t.id)
                .collect::<Vec<_>>()
        };
        let before = group(&b);
        assert_eq!(before.len(), 2);
        assert!(before.contains(&children[1]));
        let id = branch.origin.unwrap();
        b.tab_mut(id).unwrap().title = "另一标题".into();
        assert_eq!(before, group(&b));
        b.close(id, true).unwrap();
        assert_eq!(before, group(&b));
        let restored: Browser = serde_json::from_slice(&serde_json::to_vec(&b).unwrap()).unwrap();
        assert_eq!(before, group(&restored));
    }
    #[test]
    fn tree_rename_is_atomic_and_scoped() {
        let mut b = Browser::default();
        for path in ["项目/设计", "项目/开发", "项目组/文档", "已存在"] {
            let id = b.open(1, "https://one.test", None, false, true).unwrap();
            let t = b.tab_mut(id).unwrap();
            t.tier = Tier::Pinned;
            t.folder = path.into();
        }
        let g = Branch {
            ws: 1,
            env: 1,
            tier: Tier::Pinned,
            path: "项目".into(),
            origin: None,
        };
        assert!(g.rename(&mut b, "已存在", "").is_err());
        assert!(g.rename(&mut b, "项目/嵌套", "").is_err());
        assert!(g.rename(&mut b, "1/2/3/4/5/6", "").is_err());
        assert_eq!(b.in_space(1).filter(|t| g.owns(t, &b)).count(), 2);
        assert_eq!(g.rename(&mut b, "研发", "研").unwrap(), 2);
        let moved = Branch {
            path: "研发".into(),
            ..g
        };
        assert_eq!(moved.glyph(&b), "研");
        assert!(b.in_space(1).any(|t| t.folder == "研发/设计"));
        assert!(b.in_space(1).any(|t| t.folder == "项目组/文档"));
    }
}
