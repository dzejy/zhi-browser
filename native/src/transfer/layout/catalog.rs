//! The home page and address bar used separate settings in 4.0. Both
//! providers can be retained. Selecting a new default is an explicit step.
use super::*;
use zhi_data::LegacyLink;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SearchChoice {
    #[default]
    Current,
    Home,
    Address,
}

pub(super) fn current(p: &Prefs) -> &str {
    p.engines().nth(p.engine).map_or("未设定", |e| e.0)
}

fn address_builtin(old: &LegacyLayout) -> Option<usize> {
    let name = match old.settings["search"]["defaultEngine"].as_str()? {
        "google" => "Google",
        "bing" => "必应",
        "baidu" => "百度",
        "duckduckgo" => "DuckDuckGo",
        _ => return None,
    };
    ENGINES.iter().position(|e| e.0 == name)
}

fn address(old: &LegacyLayout) -> Option<(&str, &str)> {
    if old.settings["search"]["defaultEngine"] == "custom" {
        let entry = old.address_custom.as_ref()?;
        Some((&entry.name, &entry.url))
    } else {
        Some(ENGINES[address_builtin(old)?])
    }
}

fn home_index(old: &LegacyLayout) -> Option<usize> {
    old.engines
        .iter()
        .position(|entry| entry.name == old.selected_engine)
}

/// 4.0 appended the escaped term to templates with no marker. Never move
/// the term into a host or an authority, even on a bare origin.
fn home_template(raw: &str) -> String {
    if raw.contains("%s") {
        return raw.to_owned();
    }
    if raw.contains("{query}") {
        return raw.replace("{query}", "%s");
    }
    let slash = if raw
        .split_once("://")
        .is_some_and(|(_, tail)| !tail.contains(['/', '?', '#']))
    {
        "/"
    } else {
        ""
    };
    format!("{raw}{slash}%s")
}

pub(super) fn preview(p: &Prefs, old: &LegacyLayout, state: &LayoutState, m: &mut Panel) {
    let home = home_index(old);
    let bar = address(old);
    if old.aliases.is_empty()
        && old.engines.is_empty()
        && old.address_custom.is_none()
        && bar.is_none()
    {
        return;
    }
    state.option(m, Search);
    m.explain("旧首页和地址栏可以使用不同引擎。5.0 两处共用全局默认引擎，工作区已有的独立选择保持不变。自定义引擎与快捷词分别保留，同名冲突会在预览中列出。", Tone::Subtle);
    m.label(format!("全局默认 · {}", current(p)));
    if let Some(i) = home {
        m.label(format!("旧首页 · {}", old.engines[i].name));
    }
    if let Some((name, url)) = bar {
        m.paragraph(format!("旧地址栏 · {name}\n{url}"));
    }
    if state.choices.contains(&Search) && (home.is_some() || bar.is_some()) {
        let mut choices = Vec::new();
        for (label, choice, present) in [
            ("沿用当前", SearchChoice::Current, true),
            ("采用旧首页", SearchChoice::Home, home.is_some()),
            ("采用旧地址栏", SearchChoice::Address, bar.is_some()),
        ] {
            if present {
                choices.push((
                    label.to_owned(),
                    op(A::Engine(choice)),
                    state.engine == choice,
                ));
            }
        }
        m.chips(choices, 2);
    }
    if let Some(other) = &old.address_custom
        && old.settings["search"]["defaultEngine"] != "custom"
    {
        m.paragraph(format!("旧地址栏备用 · {}\n{}", other.name, other.url));
    }
}

/// Browse the original entries without constructing one panel row for each
/// link in a large imported catalog. Selection and preview are independent.
pub(super) fn listing(old: &LegacyLayout, state: &LayoutState, m: &mut Panel) {
    const PAGE: usize = 10;
    let navigation = old
        .navigation
        .iter()
        .map(|g| g.links.len().max(1))
        .sum::<usize>();
    let sections = [
        (Navigation, "导航", navigation),
        (
            Search,
            "引擎与快捷词",
            old.engines.len() + old.aliases.len(),
        ),
        (Panels, "网页面板", old.panels.len()),
        (Commands, "命令", old.commands.len()),
    ];
    let Some(&(group, _, count)) = sections
        .iter()
        .find(|(g, _, n)| *n > 0 && state.listing.is_some_and(|v| v.0 == *g))
        .or_else(|| sections.iter().find(|(_, _, n)| *n > 0))
    else {
        return;
    };
    let pages = count.div_ceil(PAGE);
    let at = state
        .listing
        .filter(|&(g, _)| g == group)
        .map_or(0, |v| v.1.min(pages - 1));
    m.section(format!("原始条目 · 第 {} / {pages} 页", at + 1));
    m.chips(
        sections
            .into_iter()
            .filter(|(_, _, n)| *n > 0)
            .map(|(g, name, n)| (format!("{name} · {n}"), op(A::Catalog(g, 0)), g == group))
            .collect(),
        2,
    );
    if at > 0 {
        m.key("上一页", op(A::Catalog(group, at - 1)));
    }
    if at + 1 < pages {
        m.key("下一页", op(A::Catalog(group, at + 1)));
    }
    let mut from = at * PAGE;
    match group {
        Navigation => {
            let mut left = PAGE;
            for category in &old.navigation {
                if left == 0 {
                    break;
                }
                let len = category.links.len().max(1);
                if from >= len {
                    from -= len;
                    continue;
                }
                m.section(format!("{} · {} 项", category.name, category.links.len()));
                if category.links.is_empty() {
                    m.label("空分类");
                    left -= 1;
                } else {
                    for l in category.links.iter().skip(from).take(left) {
                        let icon = if l.icon.is_empty() {
                            "◇"
                        } else {
                            l.icon.as_str()
                        };
                        m.paragraph(format!("{icon}  {}  {}", l.name, l.url));
                        left -= 1;
                    }
                }
                from = 0;
            }
        }
        Search => {
            for (i, entry) in old
                .engines
                .iter()
                .chain(&old.aliases)
                .enumerate()
                .skip(from)
                .take(PAGE)
            {
                if i < old.engines.len() {
                    m.paragraph(format!(
                        "引擎 · {}  {}",
                        entry.name,
                        home_template(&entry.url)
                    ));
                } else {
                    m.paragraph(format!("快捷词 · {}  {}", entry.name, entry.url));
                }
            }
        }
        Panels => {
            for entry in old.panels.iter().skip(from).take(PAGE) {
                m.paragraph(format!("{}  {}", entry.name, entry.url));
            }
        }
        Commands => {
            for entry in old.commands.iter().skip(from).take(PAGE) {
                if entry.target.is_empty() {
                    m.explain(format!("{} · 保留禁用", entry.name), Tone::Warn);
                } else {
                    m.paragraph(format!("{}  {}", entry.name, entry.target));
                }
            }
        }
        _ => {}
    }
}

pub(super) fn icons(p: &mut Prefs, old: &LegacyLayout, notes: &mut Vec<String>) {
    let mut kept = 0;
    for item in old.navigation.iter().flat_map(|g| &g.links) {
        if item.icon.is_empty() {
            continue;
        }
        if let Some(existing) = p.icons.get(&item.url) {
            if *existing != item.icon {
                kept += 1;
            }
        } else {
            p.icons.insert(item.url.clone(), item.icon.clone());
        }
    }
    if kept > 0 {
        notes.push(format!("{kept} 个图标与已有网址冲突，保留原有图标。"));
    }
}

#[derive(Default)]
struct Changes {
    skipped: usize,
    renamed: usize,
    labels: Vec<String>,
}

impl Changes {
    fn finish(self, notes: &mut Vec<String>) {
        if self.renamed > 0 {
            notes.push(format!(
                "{} 项重名或与保留字冲突，改用独立名称。",
                self.renamed
            ));
            notes.extend(self.labels);
            if self.renamed > 16 {
                notes.push("以上展示前 16 项。后续同名项目使用相同的编号规则。".into());
            }
        }
        if self.skipped > 0 {
            notes.push(format!(
                "{} 项名称、模板无效或超出容量，已跳过。原始内容保留在旧版副本。",
                self.skipped
            ));
        }
    }
}

struct Registry {
    engine: bool,
    existing: HashMap<String, (usize, String)>,
}

impl Registry {
    fn new(p: &Prefs, engine: bool) -> Self {
        let existing = if engine {
            p.engines()
                .enumerate()
                .map(|(i, (name, url))| (name.to_ascii_lowercase(), (i, url.to_owned())))
                .collect()
        } else {
            p.aliases
                .iter()
                .enumerate()
                .map(|(i, l)| (l.name.to_ascii_lowercase(), (i, l.url.clone())))
                .collect()
        };
        Self { engine, existing }
    }

    fn register(
        &mut self,
        p: &mut Prefs,
        raw_name: &str,
        url: String,
        changes: &mut Changes,
    ) -> Option<usize> {
        let name = if self.engine {
            raw_name.trim()
        } else {
            raw_name.trim().trim_start_matches('/')
        };
        if !navigation::valid_label(name, 36) {
            changes.skipped += 1;
            return None;
        }
        let mut link = Link {
            name: name.into(),
            url,
        };
        // A 4.0 name that collides with a reserved shortcut must not shadow it.
        for n in 0..=self.existing.len() + 1 {
            if n > 0 {
                let tag = if n == 1 {
                    "-4".to_owned()
                } else {
                    format!("-4-{n}")
                };
                let prefix: String = name.chars().take(36 - tag.len()).collect();
                link.name = prefix + &tag;
            }
            if !self.engine && navigation::reserved_alias(&link.name) {
                continue;
            }
            let key = link.name.to_ascii_lowercase();
            if let Some((index, old_url)) = self.existing.get(&key) {
                if old_url == &link.url {
                    return Some(*index);
                }
                continue;
            }
            let full = if self.engine {
                p.engines.len() >= 96
            } else {
                p.aliases.len() >= 480
            };
            if full || !navigation::valid_entry(&link, self.engine) {
                break;
            }
            if n > 0 {
                changes.renamed += 1;
                if changes.labels.len() < 16 {
                    changes.labels.push(format!(
                        "{} · {name} → {}",
                        if self.engine { "引擎" } else { "快捷词" },
                        link.name
                    ));
                }
            }
            let index = if self.engine {
                ENGINES.len() + p.engines.len()
            } else {
                p.aliases.len()
            };
            self.existing.insert(key, (index, link.url.clone()));
            if self.engine {
                p.engines.push(link);
            } else {
                p.aliases.push(link);
            }
            return Some(index);
        }
        changes.skipped += 1;
        None
    }
}

pub(super) fn merge(
    p: &mut Prefs,
    old: &LegacyLayout,
    state: &LayoutState,
    notes: &mut Vec<String>,
) -> Fallible {
    let mut changes = Changes::default();
    let mut aliases = Registry::new(p, false);
    if state.choices.contains(&Search) {
        let mut engines = Registry::new(p, true);
        let selected = home_index(old);
        let mut home = None;
        for (i, entry) in old.engines.iter().enumerate() {
            let url = home_template(&entry.url);
            // "Duck" was the original label for DuckDuckGo. A similarly
            // named provider with a different endpoint remains independent.
            let name = if entry.name == "Duck"
                && ENGINES.iter().any(|(n, u)| *n == "DuckDuckGo" && *u == url)
            {
                "DuckDuckGo"
            } else {
                entry.name.as_str()
            };
            let target = engines.register(p, name, url, &mut changes);
            if Some(i) == selected {
                home = target;
            }
        }
        let custom = old
            .address_custom
            .as_ref()
            .and_then(|v| engines.register(p, &v.name, v.url.clone(), &mut changes));
        for LegacyLink { name, url, .. } in &old.aliases {
            aliases.register(p, name, url.replace("{query}", "%s"), &mut changes);
        }
        p.engine = match state.engine {
            SearchChoice::Current => p.engine,
            SearchChoice::Home => home.ok_or("旧首页引擎不可用，请保留当前默认或选择旧地址栏")?,
            SearchChoice::Address => {
                let index = if old.settings["search"]["defaultEngine"] == "custom" {
                    custom
                } else {
                    address_builtin(old)
                };
                index.ok_or("旧地址栏引擎不可用，请保留当前默认或选择旧首页")?
            }
        };
    }
    if state.choices.contains(&Commands) {
        let mut links = Vec::new();
        for cmd in &old.commands {
            if cmd.target.is_empty() {
                continue;
            }
            let target = cmd.target.replace("{query}", "%s");
            match cmd.kind.as_str() {
                "search" if target.contains("%s") => {
                    aliases.register(p, &cmd.name, target, &mut changes);
                }
                "quick" if !target.contains("%s") => {
                    aliases.register(p, &cmd.name, target, &mut changes);
                }
                "open-url" if navigation::internal(&target).is_some() => {
                    aliases.register(p, &cmd.name, target, &mut changes);
                }
                "open-url" if !target.contains("%s") => {
                    if let Ok(url) = navigation::checked_web(&target) {
                        links.push(Link {
                            name: cmd.name.clone(),
                            url,
                        });
                    } else {
                        changes.skipped += 1;
                    }
                }
                _ => changes.skipped += 1,
            }
        }
        if !links.is_empty() {
            add_links(p, "4.0 快捷命令", links);
        }
    }
    changes.finish(notes);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use zhi_data::{LegacyCommand, LegacyGroup};

    fn old_link(name: &str, url: &str, icon: &str) -> LegacyLink {
        LegacyLink {
            name: name.into(),
            url: url.into(),
            icon: icon.into(),
        }
    }

    fn catalog() -> LegacyLayout {
        LegacyLayout {
            engines: vec![
                old_link("Google", "https://home.invalid/?term=", ""),
                old_link("Duck", "https://duckduckgo.com/?q=", ""),
                old_link("裸域名", "https://bare.invalid", ""),
                old_link("无效", "https://bad.invalid/?q=%s&k=%s", ""),
                old_link("无效主机", "https://%s.bad.invalid/search", ""),
            ],
            address_custom: Some(old_link("Google", "https://address.invalid/?q=%s", "")),
            settings: json!({"search":{"defaultEngine":"custom"}}),
            selected_engine: "Google".into(),
            aliases: vec![
                old_link("g", "https://alias.invalid/{query}", ""),
                old_link("bm", "zhi://all", ""),
                old_link("bad name", "https://bad.invalid/", ""),
            ],
            commands: vec![
                LegacyCommand {
                    kind: "quick".into(),
                    name: "/pages".into(),
                    target: "zhi://history".into(),
                },
                LegacyCommand {
                    kind: "quick".into(),
                    name: "/read".into(),
                    target: "https://page.invalid/".into(),
                },
                LegacyCommand {
                    kind: "search".into(),
                    name: "/s".into(),
                    target: "https://cmd.invalid/?q=%s".into(),
                },
                LegacyCommand {
                    kind: "launch-app".into(),
                    name: "/exec".into(),
                    target: String::new(),
                },
            ],
            navigation: vec![LegacyGroup {
                name: "原顺序".into(),
                links: vec![
                    old_link("乙", "https://page.invalid/2", "山"),
                    old_link("甲", "https://page.invalid/1", "Icon:Book"),
                ],
            }],
            ..Default::default()
        }
    }

    #[test]
    fn different_defaults_and_colliding_names_need_no_overwrite() {
        let p = Prefs::default();
        let old = catalog();
        let mut state = LayoutState {
            choices: HashSet::from([Search]),
            ..Default::default()
        };
        let d = compose(&p, &old, &state).unwrap();
        assert_eq!(d.after.engine, p.engine);
        assert_eq!(d.after.engines.len(), 3);
        assert_eq!(d.after.engines[0].url, "https://home.invalid/?term=%s");
        assert_eq!(d.after.engines[1].url, "https://bare.invalid/%s");
        assert_eq!(d.after.engines[2].url, "https://address.invalid/?q=%s");
        assert_eq!(d.after.aliases[p.aliases.len()].name, "g-4");
        assert_eq!(d.after.aliases[p.aliases.len() + 1].name, "bm-4");
        assert_eq!(d.after.icons, p.icons);
        assert_eq!(d.after.categories, p.categories);
        assert!(d.notes.iter().any(|v| v.contains("Google-4")));
        assert!(!d.after.aliases.iter().any(|e| e.name == "pages"));
        state.engine = SearchChoice::Home;
        let home = compose(&p, &old, &state).unwrap().after;
        assert_eq!(current(&home), "Google-4");
        state.engine = SearchChoice::Address;
        let bar = compose(&home, &old, &state).unwrap().after;
        assert_eq!(current(&bar), "Google-4-2");
        assert_eq!(bar.engines, home.engines);
        assert_eq!(bar.aliases, home.aliases);
        assert!(!bar.aliases.iter().any(|e| e.name == "bad name"));
        assert!(bar.valid());
        assert!(compose(&bar, &old, &state).is_err());
    }

    #[test]
    fn inactive_custom_default_and_invalid_active_choice_are_distinct() {
        let p = Prefs::default();
        let mut old = catalog();
        let state = LayoutState {
            engine: SearchChoice::Address,
            choices: HashSet::from([Search]),
            ..Default::default()
        };
        old.settings["search"]["defaultEngine"] = json!("bing");
        let b = compose(&p, &old, &state).unwrap().after;
        assert_eq!(current(&b), "必应");
        assert_eq!(b.engines.len(), 3);
        old.settings["search"]["defaultEngine"] = json!("custom");
        old.address_custom = None;
        assert!(compose(&p, &old, &state).is_err());
    }

    #[test]
    fn static_aliases_and_navigation_keep_full_url_identity_and_previous_icons() {
        let mut p = Prefs::default();
        p.icons.insert("https://page.invalid/1".into(), "原".into());
        let old = catalog();
        let state = LayoutState {
            choices: HashSet::from([Navigation, Commands]),
            ..Default::default()
        };
        let d = compose(&p, &old, &state).unwrap();
        assert_eq!(d.before, p);
        assert_eq!(d.after.icons["https://page.invalid/1"], "原");
        assert_eq!(d.after.icons["https://page.invalid/2"], "山");
        assert_eq!(d.after.categories.last().unwrap().links[0].name, "乙");
        assert_eq!(d.after.engines, p.engines);
        assert_eq!(d.after.engine, p.engine);
        let open = |s: &str| navigation::classify(s, ENGINES[0].1, &d.after.aliases);
        assert_eq!(open("/pages").unwrap(), "zhi://history");
        assert_eq!(open("/read").unwrap(), "https://page.invalid/");
        assert_eq!(open("/s 1").unwrap(), "https://cmd.invalid/?q=1");
        assert!(open("/exec").is_err());
        assert!(open("/read secret").is_err());
        assert!(compose(&d.after, &old, &state).is_err());
    }
}
