//! Build an inert copy of the old session. Raw 4.0 IDs stay in the preview
//! only. Reopening a copy does not depend on old names or on the source path.
use super::*;
use crate::model::Tab;
use sha2::{Digest, Sha256};

const PER_PAGE: usize = 10;

#[derive(PartialEq, Eq)]
struct WorkspaceCopy {
    source: usize,
    key: String,
    name: String,
    tabs: Vec<usize>,
}

#[derive(Default, PartialEq, Eq)]
pub(super) struct Plan {
    copies: Vec<WorkspaceCopy>,
    existing: usize,
    removed: usize,
    omitted: usize,
    renamed: usize,
}

fn origin(id: &str) -> String {
    let mut digest = Sha256::new();
    digest.update(b"ZhiBrowser/4.0/workspace\0");
    digest.update(id.as_bytes());
    format!("{:x}", digest.finalize())
}

impl Plan {
    fn map(b: &Browser, old: &LegacyLayout, state: &LayoutState) -> Fallible<Self> {
        if old.workspaces.is_empty() {
            return Err("没有可恢复的工作区".into());
        }
        let active = b
            .workspaces
            .iter()
            .filter_map(|w| w.legacy_key.as_deref())
            .collect::<HashSet<_>>();
        let removed = b
            .recycled
            .iter()
            .filter_map(|v| v.workspace.legacy_key.as_deref())
            .collect::<HashSet<_>>();
        let mut names = b
            .workspaces
            .iter()
            .chain(b.recycled.iter().map(|r| &r.workspace))
            .map(|w| w.name.clone())
            .collect::<HashSet<_>>();
        let mut seen = HashSet::new();
        let mut suffix: HashMap<String, usize> = HashMap::new();
        let mut indexes = HashMap::new();
        let mut plan = Self::default();
        for (source, space) in old.workspaces.iter().enumerate() {
            if space.id.is_empty() || !seen.insert(space.id.as_str()) {
                return Err("旧工作区标识缺失或重复，原件保留。".into());
            }
            let key = origin(&space.id);
            if active.contains(key.as_str()) {
                plan.existing += 1;
                continue;
            }
            if removed.contains(key.as_str()) {
                plan.removed += 1;
                continue;
            }
            if state.omit.contains(&source) {
                plan.omitted += 1;
                continue;
            }
            let title = space.name.trim();
            let base = format!(
                "4.0 · {}",
                if title.is_empty() {
                    "旧工作区".to_owned()
                } else {
                    short(title, 60)
                }
            );
            let number = suffix.entry(base.clone()).or_default();
            let name = loop {
                *number += 1;
                let label = if *number == 1 {
                    base.clone()
                } else {
                    format!("{base} ({number})")
                };
                if names.insert(label.clone()) {
                    break label;
                }
            };
            if name != base {
                plan.renamed += 1;
            }
            indexes.insert(space.id.as_str(), plan.copies.len());
            plan.copies.push(WorkspaceCopy {
                source,
                key,
                name,
                tabs: Vec::new(),
            });
        }
        for (index, tab) in old.tabs.iter().enumerate() {
            if !seen.contains(tab.workspace.as_str()) {
                return Err("发现无法核对归属的标签，原件保留。".into());
            }
            if let Some(&at) = indexes.get(tab.workspace.as_str()) {
                if !b.prefs.restore && !tab.pinned {
                    return Err(
                        "当前设置不保留普通标签。请开启会话恢复，或不选含普通标签的旧工作区。"
                            .into(),
                    );
                }
                plan.copies[at].tabs.push(index);
            }
        }
        Ok(plan)
    }

    pub(super) fn prepare(
        b: &Browser,
        old: &LegacyLayout,
        state: &LayoutState,
        draft: &mut Draft,
    ) -> Fallible {
        if !state.choices.contains(&Pages) {
            return Ok(());
        }
        let plan = Self::map(b, old, state)?;
        if plan.existing + plan.removed + plan.omitted > 0 {
            draft.notes.push(format!(
                "跳过已导入 {} 个、已移除 {} 个、本次未选 {} 个工作区。已移除的副本可在工作区管理中恢复。",
                plan.existing, plan.removed, plan.omitted
            ));
        }
        if plan.copies.is_empty() {
            if draft.after == draft.before {
                return Err(format!("没有新的工作区可恢复。{}", draft.notes.join(" ")));
            }
            return Ok(());
        }
        if plan.renamed > 0 {
            draft.notes.push(format!(
                "{} 个工作区重名，将按顺序添加编号，已有内容保持不变。",
                plan.renamed
            ));
        }
        let tabs = plan.copies.iter().map(|v| v.tabs.len()).sum::<usize>();
        let empty = plan.copies.iter().filter(|v| v.tabs.is_empty()).count();
        draft.notes.push(format!(
            "新建 {} 个工作区，{} 个标签保持未加载。副本共享一个新的暂停联网环境。",
            plan.copies.len(),
            tabs
        ));
        if empty > 0 {
            draft
                .notes
                .push(format!("{empty} 个空工作区各保留一张新标签页。"));
        }
        draft.spaces = Some(plan);
        Ok(())
    }

    pub(super) fn apply(
        &self,
        b: &mut Browser,
        old: &LegacyLayout,
        state: &LayoutState,
        window: Id,
    ) -> Fallible<Vec<(Id, Vec<Id>)>> {
        if &Self::map(b, old, state)? != self {
            return Err("工作区列表或选择已更改，请重新预览。".into());
        }
        let active = b.active;
        let previous = b.previous;
        let selection = b.selected.clone();
        let mut shared = None;
        let mut created = Vec::new();
        for mapped in &self.copies {
            let src = &old.workspaces[mapped.source];
            let ws = b.space_create(
                &mapped.name,
                shared
                    .map(NewIdentity::Share)
                    .unwrap_or(NewIdentity::Independent),
                "pause".into(),
            )?;
            let space = b.space_mut(ws).ok_or("建立工作区失败")?;
            space.window = window;
            space.legacy_key = Some(mapped.key.clone());
            let env = space.environment;
            shared = Some(env);
            if !src.icon.trim().is_empty() && src.icon.chars().count() <= 4 {
                space.icon = src.icon.clone()
            }
            if let Some(hex) = src.color.strip_prefix('#').filter(|s| s.len() == 6)
                && let Ok(n) = u32::from_str_radix(hex, 16)
            {
                space.color = n
            }
            let blank = space.active;
            let mut ids = vec![blank];
            for (offset, &index) in mapped.tabs.iter().enumerate() {
                let tab = &old.tabs[index];
                let id = if offset == 0 { blank } else { b.allocate() };
                let mut t = Tab::new(id, ws, env, navigation::validate(&tab.url)?);
                if !t.durable() {
                    return Err("旧版标签不再允许持久化。取消本工作区后仍可恢复其他内容。".into());
                }
                if !tab.title.is_empty() {
                    t.title = short(&tab.title, 240)
                }
                if tab.pinned {
                    t.tier = Tier::Pinned;
                    t.start = t.url.clone()
                }
                t.scroll = tab.scroll_y.clamp(0, i32::MAX as i64) as i32;
                if offset == 0 {
                    // Reuse the empty tab created with a new workspace. Never
                    // leave an extra page or a spurious recently closed item.
                    *b.tab_mut(blank).ok_or("初始页面不存在")? = t;
                } else {
                    b.tabs.push(t);
                    ids.push(id);
                }
                if old.active_tab == Some(index) {
                    b.space_mut(ws).ok_or("恢复工作区失效")?.active = id
                }
            }
            created.push((ws, ids));
        }
        b.active = active;
        b.previous = previous;
        b.selected = selection;
        Ok(created)
    }
}

pub(super) fn preview(b: &Browser, old: &LegacyLayout, state: &LayoutState, m: &mut Panel) {
    m.title = "工作区副本".into();
    let n = old.workspaces.len();
    if n == 0 {
        m.status("未找到可恢复的工作区或标签", Tone::Subtle);
        return;
    }
    state.option(m, Pages);
    m.explain("选中的副本使用一个新的共享环境，初始暂停联网。保留旧工作区组织和固定页顺序。网页与登录状态不会自动载入。",Tone::Subtle);
    m.explain("4.0 的最近关闭列表仅存在于原进程中，会话文件没有此列表。这里仅恢复已保存在会话文件中的标签。",Tone::Subtle);
    let index = state.space.min(n - 1);
    let space = &old.workspaces[index];
    let key = origin(&space.id);
    m.section(format!(
        "工作区 {} / {n} · {} {}",
        index + 1,
        space.icon,
        space.name
    ));
    if n > 1 {
        let mut entries = vec![];
        if index > 0 {
            entries.push(("上一个工作区".into(), op(A::Space(index - 1, 0)), false));
        }
        if index + 1 < n {
            entries.push(("下一个工作区".into(), op(A::Space(index + 1, 0)), false));
        }
        m.chips(entries, 2);
    }
    if b.workspaces
        .iter()
        .any(|w| w.legacy_key.as_ref() == Some(&key))
    {
        m.status("已导入，本次跳过", Tone::Subtle);
    } else if b
        .recycled
        .iter()
        .any(|v| v.workspace.legacy_key.as_ref() == Some(&key))
    {
        m.explain(
            "这个副本已移除，本次跳过。可在工作区管理中恢复。",
            Tone::Subtle,
        );
    } else if state.choices.contains(&Pages) {
        m.toggle(
            "复制这个工作区",
            !state.omit.contains(&index),
            op(A::Omit(index)),
        );
    }
    let matching = old
        .tabs
        .iter()
        .enumerate()
        .filter(|(_, tab)| tab.workspace == space.id);
    let count = matching.clone().count();
    let pages = count.div_ceil(PER_PAGE).max(1);
    let page = state.entries.min(pages - 1);
    m.label(format!("共 {count} 个标签 · 第 {} / {pages} 页", page + 1));
    if page > 0 {
        m.key("上一页", op(A::Space(index, page - 1)));
    }
    if page + 1 < pages {
        m.key("下一页", op(A::Space(index, page + 1)));
    }
    for (i, tab) in matching.skip(page * PER_PAGE).take(PER_PAGE) {
        let active = if old.active_tab == Some(i) {
            "原先选中 · "
        } else {
            ""
        };
        let pin = if tab.pinned { "固定 · " } else { "" };
        m.paragraph(format!(
            "{active}{pin}{} · 滚动 {} 像素\n{}",
            tab.title, tab.scroll_y, tab.url
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zhi_data::{LegacyTab, LegacyWorkspace};

    fn source() -> LegacyLayout {
        let mut old = LegacyLayout {
            active_workspace: "source-A".into(),
            active_tab: Some(2),
            ..Default::default()
        };
        for id in ["source-A", "source-B", "source-C"] {
            old.workspaces.push(LegacyWorkspace {
                id: id.into(),
                name: "共享名称".into(),
                ..Default::default()
            });
        }
        for (i, owner) in ["source-A", "source-B", "source-A", "source-C"]
            .into_iter()
            .enumerate()
        {
            old.tabs.push(LegacyTab {
                workspace: owner.into(),
                url: format!("https://session.invalid/{i}"),
                pinned: i == 0,
                title: format!("旧标签 {i}"),
                scroll_y: (10 * i) as i64,
                ..Default::default()
            });
        }
        old
    }

    #[test]
    fn repeated_names_keep_their_order_and_local_renames_do_not_duplicate_old_ids() {
        let old = source();
        let mut b = Browser::default();
        let state = LayoutState {
            choices: HashSet::from([Pages]),
            ..Default::default()
        };
        let plan = Plan::map(&b, &old, &state).unwrap();
        let copy = plan.apply(&mut b, &old, &state, 1).unwrap();
        assert_eq!(copy.len(), 3);
        assert_eq!(b.tabs.len(), 5);
        assert!(b.closed.is_empty());
        let one = b.space(copy[0].0).unwrap();
        let two = b.space(copy[1].0).unwrap();
        assert_eq!(one.name, "4.0 · 共享名称");
        assert_eq!(two.name, "4.0 · 共享名称 (2)");
        assert_ne!(one.legacy_key, two.legacy_key);
        assert_eq!(one.environment, two.environment);
        assert_eq!(one.active, copy[0].1[1]);
        let tabs: Vec<_> = b.in_space(one.id).collect();
        assert_eq!(tabs[0].tier, Tier::Pinned);
        assert_eq!(tabs[0].start, "https://session.invalid/0");
        assert_eq!(tabs[1].url, "https://session.invalid/2");
        assert_eq!(tabs[1].scroll, 20);
        b.space_mut(copy[0].0).unwrap().name = "本地改名".into();
        let serialized = serde_json::to_string(&b.snapshot()).unwrap();
        assert!(!serialized.contains("source-A"));
        let restored = Browser::parse(&serialized).unwrap();
        let again = Plan::map(&restored, &old, &state).unwrap();
        assert_eq!(again.existing, 3);
        assert!(again.copies.is_empty());
    }

    #[test]
    fn omitted_and_removed_workspaces_are_never_silently_reintroduced() {
        let old = source();
        let mut b = Browser::default();
        let mut state = LayoutState {
            choices: HashSet::from([Pages]),
            ..Default::default()
        };
        let stale = Plan::map(&b, &old, &state).unwrap();
        state.omit.insert(1);
        assert!(stale.apply(&mut b, &old, &state, 1).is_err());
        assert_eq!(b.tabs.len(), 1);
        let partial = Plan::map(&b, &old, &state).unwrap();
        assert_eq!(partial.omitted, 1);
        let added = partial.apply(&mut b, &old, &state, 1).unwrap();
        assert_eq!(added.len(), 2);
        assert!(!b.tabs.iter().any(|t| t.url == "https://session.invalid/1"));
        rollback_spaces(&mut b, &added, 1).unwrap();
        state.omit.clear();
        let missing = Plan::map(&b, &old, &state).unwrap();
        assert_eq!(missing.removed, 2);
        assert_eq!(missing.copies.len(), 1);
        assert_eq!(missing.copies[0].source, 1);
        missing.apply(&mut b, &old, &state, 1).unwrap();
        assert_eq!(b.tabs.len(), 2);
        assert_eq!(b.recycled.len(), 2);
    }
}
