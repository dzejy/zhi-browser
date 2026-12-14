//! Migration is opt-in per group. An old panel edge is never docking consent.
use super::migration::{ImportAction, ImportPage, TOOL, do_, go};
use super::*;
use crate::model::{Browser, NewIdentity, Tier};
use crate::navigation::{self, Category, ENGINES, Link};
use crate::prefs::{ACCENTS, BASES, Layout, Prefs, Side};
use serde_json::{Value, json};
use zhi_data::{ImportPlan, LegacyLayout};
mod catalog;
mod services;
mod session;
use catalog::SearchChoice;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutPage {
    Home,
    Look,
    Tools,
    Links,
    Keys,
    Pages,
    Permissions,
    Rules,
    SubmitRules,
    Approve,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutAction {
    Toggle(Group),
    Engine(SearchChoice),
    Catalog(Group, usize),
    Space(usize, usize),
    Omit(usize),
    Template(usize),
    ResolvePin(usize, Tool),
    KeyPage(usize),
    RulePage(usize),
    Rule(usize),
    ApplyRules,
    DownloadPreferences,
    Preview,
    Apply,
    Undo,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Group {
    Style,
    Colors,
    ThemeColors,
    Snow,
    Bar,
    AllBars,
    Navigation,
    Search,
    Panels,
    Commands,
    Hands,
    Sleep,
    Pages,
}
use Group::*;
use LayoutAction as A;
use LayoutPage as P;
fn op(a: A) -> Intent {
    do_(ImportAction::Layout(a))
}
fn show(p: P) -> Intent {
    go(ImportPage::Layout(p))
}
fn page_is(p: P) -> Page {
    Page::Import(ImportPage::Layout(p))
}
fn title(g: Group) -> &'static str {
    match g {
        Style => "沿用已识别的风格",
        Colors => "应用底色、强调色和密度",
        ThemeColors => "采用附加主题的可用颜色",
        Snow => "应用雪量和暂停选择",
        Bar => "新增并选用此工具布局",
        AllBars => "将其他模板加入列表",
        Navigation => "按原顺序追加导航分类与图标",
        Search => "加入搜索引擎和地址栏快捷词",
        Panels => "保留网页面板链接",
        Commands => "迁移应用内快捷键和网页命令",
        Hands => "恢复标签点击、滚轮和手势映射",
        Sleep => "恢复自动休眠时间",
        Pages => "在暂停联网的副本恢复工作区与标签",
    }
}
struct Draft {
    before: Prefs,
    after: Prefs,
    spaces: Option<session::Plan>,
    notes: Vec<String>,
}
struct Applied {
    before: Prefs,
    after: Prefs,
    copied: Vec<(Id, Vec<Id>)>,
}
#[derive(Default)]
pub(super) struct LayoutState {
    choices: HashSet<Group>,
    engine: SearchChoice,
    listing: Option<(Group, usize)>,
    space: usize,
    entries: usize,
    omit: HashSet<usize>,
    template: usize,
    hide_conflicts: HashSet<(usize, Tool)>,
    keys: usize,
    rules: services::Selection,
    draft: Option<Draft>,
    undo: Option<Applied>,
}
impl LayoutState {
    pub(super) fn index_rules(&mut self, plan: &ImportPlan) {
        self.rules.read(plan);
    }
    pub(super) fn reset(&mut self) {
        self.choices.clear();
        self.engine = SearchChoice::Current;
        self.listing = None;
        self.space = 0;
        self.entries = 0;
        self.omit.clear();
        self.template = 0;
        self.hide_conflicts.clear();
        self.keys = 0;
        self.rules.clear();
        self.draft = None
    }
    pub(super) fn can_undo(&self) -> bool {
        self.undo.is_some()
    }
    fn option(&self, m: &mut Panel, k: Group) {
        m.toggle(title(k), self.choices.contains(&k), op(A::Toggle(k)))
    }
}
fn tool(s: &str) -> Option<Tool> {
    use Tool::*;
    Some(match s {
        "downloads" => Downloads,
        "proxy" => Proxy,
        "media" | "sniffer" => Sniff,
        "ai" => Ai,
        "note" => Note,
        "screenshot" => Screenshot,
        "history" => History,
        "split" => Split,
        "star" => Star,
        "bookmarks" => Bookmarks,
        "translate" => Translate,
        "reader" => Read,
        "moon" => Dark,
        "shield" => Filter,
        "command" => Command,
        "panel" => WebPanel,
        "code" => Scripts,
        "private" => Private,
        "theme" => Theme,
        "extensions" => Extensions,
        "variant" => Style,
        "settings" => Settings,
        "quick" => Quick,
        "home" => Home,
        "forward" => Forward,
        "refresh" | "reload" => Reload,
        _ => return None,
    })
}
fn tools(v: &Value) -> Vec<Tool> {
    let mut out = Vec::new();
    for t in v
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().and_then(tool))
    {
        if !out.contains(&t) {
            out.push(t)
        }
    }
    out
}
fn names(items: &[Tool]) -> String {
    items
        .iter()
        .map(|t| t.label())
        .collect::<Vec<_>>()
        .join(" · ")
}
fn old_style(s: &str) -> Option<crate::prefs::Style> {
    match s {
        "lumen" => Some(crate::prefs::Style::Lumen),
        "elegant" => Some(crate::prefs::Style::Elegant),
        _ => None,
    }
}
fn colour(old: &LegacyLayout) -> Option<usize> {
    match old.theme.as_str() {
        "void" | "black" => Some(0),
        "ocean" | "blue" => Some(1),
        "nebula" | "purple" => Some(2),
        "forest" => Some(3),
        "charcoal" | "gray" => Some(4),
        "light" | "white" => Some(5),
        "apple" => Some(6),
        _ => None,
    }
}
fn accent(old: &LegacyLayout) -> Option<usize> {
    let key = old.settings["themeColor"].as_str()?;
    [
        "indigo", "violet", "rose", "teal", "amber", "emerald", "sky", "crimson",
    ]
    .iter()
    .position(|name| *name == key)
}
fn legacy_accent_rgb(old: &LegacyLayout) -> Option<u32> {
    let rgb = old.settings["appearance"]["accentColor"]
        .as_str()?
        .strip_prefix('#')?;
    (rgb.len() == 6 && rgb.bytes().all(|c| c.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(rgb, 16).ok())
        .flatten()
}
fn color_name(preset: &str, rgb: Option<u32>) -> String {
    rgb.map_or_else(|| preset.to_owned(), |v| format!("#{v:06X}"))
}
fn theme_colors(old: &LegacyLayout) -> (Option<u32>, Option<u32>) {
    let value = |key: &str| {
        old.settings["themes"][key]
            .as_u64()
            .filter(|v| *v <= 0x00ff_ffff)
            .map(|v| v as u32)
    };
    (value("base_rgb"), value("accent_rgb"))
}
fn layout_at(old: &LegacyLayout, i: usize) -> Fallible<&Value> {
    if i == 0 {
        Ok(&old.layout)
    } else {
        old.other_layouts
            .get(i - 1)
            .ok_or_else(|| "布局已失效".into())
    }
}
fn old_hidden(old: &LegacyLayout, raw: &Value) -> Vec<Tool> {
    let mut hidden = tools(&raw["hidden"]);
    hidden.extend(tools(&raw["titleHidden"]));
    let toggle = &old.settings["toolbar"];
    for (key, item) in [
        ("forwardButton", Tool::Forward),
        ("reloadStopButton", Tool::Reload),
        ("proxyButton", Tool::Proxy),
        ("homeButton", Tool::Home),
        ("adBlockButton", Tool::Filter),
        ("darkModeButton", Tool::Dark),
        ("translateButton", Tool::Translate),
        ("readerButton", Tool::Read),
        ("bookmarkButton", Tool::Star),
        ("bookmarksButton", Tool::Bookmarks),
        ("historyButton", Tool::History),
        ("downloadsButton", Tool::Downloads),
        ("snifferButton", Tool::Sniff),
        ("scriptsButton", Tool::Scripts),
        ("webPanelButton", Tool::WebPanel),
        ("splitViewButton", Tool::Split),
        ("aiButton", Tool::Ai),
        ("settingsButton", Tool::Settings),
    ] {
        if toggle[key] == false && !hidden.contains(&item) {
            hidden.push(item)
        }
    }
    let mut seen = HashSet::new();
    hidden.retain(|t| seen.insert(*t));
    hidden
}
fn conflicting_pins(old: &LegacyLayout, raw: &Value) -> Vec<Tool> {
    let hidden = old_hidden(old, raw);
    tools(&raw["pins"])
        .into_iter()
        .filter(|t| hidden.contains(t))
        .collect()
}
fn mapped_layout(
    start: &Layout,
    old: &LegacyLayout,
    raw: &Value,
    state: &LayoutState,
    template: usize,
) -> Fallible<Layout> {
    let mut layout = start.clone();
    // A new template has no explicit per-tool pinning or theme choice.
    // Keep those choices attached to the user's existing template.
    layout.variant = None;
    layout.docks.clear();
    layout.dock_widths.clear();
    layout.more.clear();
    let workspace = &old.settings["workspace"];
    let name = raw["name"]
        .as_str()
        .filter(|n| !n.trim().is_empty())
        .unwrap_or("旧版布局");
    layout.name = format!("4.0 · {}", short(name, 32));
    layout.vertical = match workspace["tabLayout"].as_str() {
        Some("vertical") => true,
        Some("horizontal") => false,
        _ => layout.vertical,
    };
    layout.sidebar = match raw["sidebarSide"].as_str() {
        Some("left") => Side::Left,
        Some("right") => Side::Right,
        _ => layout.sidebar,
    };
    let setting = |v: &Value, default: u16, min: u16, max: u16| {
        v.as_u64()
            .and_then(|n| u16::try_from(n).ok())
            .filter(|n| *n >= min && *n <= max)
            .unwrap_or(default)
    };
    layout.rail = setting(&workspace["sidebarWidth"], layout.rail, 160, 500);
    layout.address = setting(&raw["addressWidth"], layout.address, 0, 1800);
    layout.tabs = setting(&raw["tabWidth"], layout.tabs, 116, 460);
    layout.bar_height = setting(&raw["bookmarkSize"], layout.bar_height, 28, 52);
    layout.dock_width = setting(&raw["panelWidth"], layout.dock_width, 312, 980);
    layout.bar = old.settings["showBookmarkBar"]
        .as_bool()
        .unwrap_or(layout.bar);
    layout.show_links = raw["showLinks"].as_bool().unwrap_or(layout.show_links);
    layout.show_clock = raw["showClock"].as_bool().unwrap_or(layout.show_clock);
    let mut pins = tools(&raw["pins"]);
    if !raw["pins"].is_array() {
        pins = layout.pinned.clone()
    }
    let mut hidden = old_hidden(old, raw);
    // 5.0 pins Downloads by default. That fallback must not supersede an
    // explicit 4.0 hide when the older profile has no pins list.
    pins.retain(|t| {
        !hidden.contains(t)
            || (raw["pins"].is_array() && !state.hide_conflicts.contains(&(template, *t)))
    });
    hidden.retain(|t| !pins.contains(t));
    let mut ordered = tools(&raw["order"]);
    for &t in &pins {
        if !ordered.contains(&t) {
            ordered.push(t)
        }
    }
    let mut title = tools(&raw["titleOrder"]);
    title.retain(|v| !hidden.contains(v) && !ordered.contains(v));
    for old in &layout.title {
        if !title.contains(old) && !ordered.contains(old) && !hidden.contains(old) {
            title.push(*old)
        }
    }
    let mut left = Vec::new();
    let mut right = Vec::new();
    for &t in start.left.iter().chain(&start.right) {
        if !ordered.contains(&t) && !hidden.contains(&t) && !title.contains(&t) {
            if start.left.contains(&t) {
                left.push(t)
            } else {
                right.push(t)
            }
        }
    }
    for t in ordered.into_iter().filter(|v| !hidden.contains(v)) {
        if start.left.contains(&t) || (!start.right.contains(&t) && crate::prefs::LEFT.contains(&t))
        {
            left.push(t)
        } else {
            right.push(t)
        }
    }
    layout.left = left;
    layout.right = right;
    layout.title = title;
    layout.hidden = hidden;
    layout.pinned = pins;
    if !layout.valid() {
        return Err("旧布局映射后无法通过按钮归属或尺寸校验。原布局保留。".into());
    }
    Ok(layout)
}
fn add_template(prefs: &mut Prefs, layout: Layout) -> usize {
    if let Some(i) = prefs.layouts.iter().position(|v| *v == layout) {
        return i;
    }
    prefs.layouts.push(layout);
    prefs.layouts.len() - 1
}
fn add_links(prefs: &mut Prefs, name: &str, links: Vec<Link>) {
    let g = Category {
        name: name.to_owned(),
        links,
    };
    if !prefs.categories.contains(&g) {
        prefs.categories.push(g)
    }
}
fn compose(prefs: &Prefs, old: &LegacyLayout, state: &LayoutState) -> Fallible<Draft> {
    let mut after = prefs.clone();
    let selected = |k| state.choices.contains(&k);
    let mut notes = Vec::new();
    if selected(Style) {
        after.style = old_style(&old.previous_style).ok_or("旧版风格来源未识别，保留当前风格")?
    }
    if selected(Colors) {
        if let Some(base) = colour(old) {
            after.base = base;
            after.base_rgb = None;
        }
        if let Some(theme) = accent(old) {
            after.accent = theme;
            after.accent_rgb = None;
        } else if let Some(rgb) = legacy_accent_rgb(old) {
            after.accent_rgb = Some(rgb);
        }
        match old.settings["appearance"]["themeMode"].as_str() {
            Some("system") => after.system = true,
            Some(mode @ ("dark" | "light")) => {
                after.dark = mode == "dark";
                after.system = false
            }
            _ => {}
        }
        after.density = match old.settings["appearance"]["density"].as_str() {
            Some("compact") => 0,
            Some("normal") => 1,
            Some("comfortable" | "spacious") => 2,
            _ => after.density,
        }
    }
    if selected(ThemeColors) {
        let (base, accent) = theme_colors(old);
        if base.is_none() && accent.is_none() {
            return Err("附加主题没有可应用的颜色，当前设置保留".into());
        }
        after.base_rgb = base.or(after.base_rgb);
        after.accent_rgb = accent.or(after.accent_rgb);
        if selected(Colors) {
            notes.push("外观与附加主题同时选中。附加主题的可用纯色优先，缺项沿用外观设置。".into());
        }
        notes.push("仅使用附加主题的纯色。未安装扩展，也未读取图片和外部路径。".into());
    }
    if selected(Snow) {
        after.snow = match old.snow_mode.as_str() {
            "off" => 0,
            "normal" => 2,
            "extreme" => 3,
            _ => after.snow,
        };
        after.paused = old.snow_paused
    }
    if selected(Bar) {
        let raw = layout_at(old, state.template)?;
        let layout = mapped_layout(prefs.layout(), old, raw, state, state.template)?;
        let conflicts = conflicting_pins(old, raw);
        if !conflicts.is_empty() {
            let decisions = conflicts
                .iter()
                .map(|t| {
                    format!(
                        "{} · {}",
                        t.label(),
                        if layout.hidden.contains(t) {
                            "隐藏"
                        } else {
                            "固定"
                        }
                    )
                })
                .collect::<Vec<_>>()
                .join("，");
            notes.push(format!(
                "旧版同时固定和隐藏的工具已分别处理。{decisions}。返回「工具与布局」可以调整。"
            ));
        }
        notes.push(format!(
            "使用 {}。新布局跟随全局风格，工具在触发处展开。原布局和独立停靠保留。",
            layout.name
        ));
        after.layout = add_template(&mut after, layout)
    }
    if selected(Style) || selected(Colors) || selected(ThemeColors) || selected(Snow) {
        notes.push("外观只应用于全局偏好。已有独立风格的布局保留原设置。".into());
    }
    if selected(AllBars) {
        for (index, raw) in old.other_layouts.iter().enumerate() {
            let layout = mapped_layout(prefs.layout(), old, raw, state, index + 1)?;
            add_template(&mut after, layout);
        }
    }
    if selected(Navigation) {
        for g in &old.navigation {
            let links = g
                .links
                .iter()
                .map(|l| Link {
                    name: l.name.clone(),
                    url: l.url.clone(),
                })
                .collect();
            add_links(&mut after, &g.name, links)
        }
        catalog::icons(&mut after, old, &mut notes);
    }
    if selected(Search) || selected(Commands) {
        catalog::merge(&mut after, old, state, &mut notes)?;
    }
    if selected(Panels) {
        for entry in &old.panels {
            let link = Link {
                name: entry.name.clone(),
                url: navigation::checked_web(&entry.url)?,
            };
            if !after.sites.contains(&link) {
                after.sites.push(link)
            }
        }
    }
    if selected(Commands) && !old.shortcuts.is_empty() {
        let explanations = after.shortcuts.import(&old.shortcuts);
        notes.push(format!(
            "已核对 {} 条快捷键。全局快捷键需另行启用。",
            old.shortcuts.len()
        ));
        notes.extend(explanations);
    }
    if selected(Hands) {
        let personal = &old.settings["personal"];
        if let Some(value) = personal["doubleClose"].as_bool() {
            after.double_close = value;
            if value && after.previous_click {
                after.previous_click = false;
                notes.push(
                    "双击关闭与再次点击返回上一标签共用点击区。已按旧版选择关闭返回上一标签。"
                        .into(),
                );
            }
        }
        if let Some(value) = personal["wheel"].as_bool() {
            after.hands.wheel_tabs = value;
        }
        if let Some(value) = personal["rightClose"].as_bool() {
            after.hands.right_close = value;
        }
        let enabled = after.hands.gestures;
        if personal["gestures"].is_object() {
            notes.extend(after.hands.import(&personal["gestures"]));
        }
        after.hands.gestures = enabled;
        notes.push(format!(
            "双击关闭{}，右键关闭{}，滚轮切换{}。手势总开关保持{}。",
            on(after.double_close),
            on(after.hands.right_close),
            on(after.hands.wheel_tabs),
            on(enabled)
        ));
    }
    if selected(Sleep) {
        after.idle_minutes = sleep_minutes(&old.settings["hibernation"])?;
        notes.push(if after.idle_minutes == 0 {
            "关闭全局自动休眠。现有工作区单独设置保留。".into()
        } else {
            format!(
                "全局自动休眠调整到 {} 分钟。现有工作区单独设置保留。",
                after.idle_minutes
            )
        });
    }
    if !after.valid() {
        return Err("迁移将超出导航容量或布局约束。请减少选择，原设置保留。".into());
    }
    if &after == prefs && !selected(Pages) {
        if !notes.is_empty() {
            return Err(format!("没有可应用的差异。{}", notes.join(" ")));
        }
        return Err("没有可应用的差异。已保留现有设置。".into());
    }
    Ok(Draft {
        before: prefs.clone(),
        after,
        spaces: None,
        notes,
    })
}
fn on(enabled: bool) -> &'static str {
    if enabled { "开启" } else { "关闭" }
}
fn sleep_minutes(raw: &Value) -> Fallible<u32> {
    match raw["enabled"].as_bool() {
        Some(false) => Ok(0),
        Some(true) if raw["exceptions"].as_u64() != Some(0) => {
            Err("旧版有自动休眠例外，无法保证这些页面继续受保护。保留当前设置。".into())
        }
        Some(true) => raw["timeoutMinutes"]
            .as_u64()
            .filter(|n| (1..=1440).contains(n))
            .map(|n| n as u32)
            .ok_or_else(|| "旧版自动休眠时间未知，保留当前设置。".into()),
        None => Err("旧版自动休眠状态未知，保留当前设置。".into()),
    }
}
fn no_conflict(current: &Prefs, expected: &Prefs) -> bool {
    let mut clone = expected.clone();
    clone.recent_tools.clone_from(&current.recent_tools);
    clone == *current
}
fn rollback_spaces(b: &mut Browser, added: &[(Id, Vec<Id>)], win: Id) -> Fallible {
    for (ws, ids) in added {
        if b.active == *ws
            || !b.in_space(*ws).map(|t| t.id).eq(ids.iter().copied())
            || b.in_space(*ws).any(|t| t.live() || t.act.dirty)
        {
            return Err("恢复的页面已打开或变更。为保留后续工作，请先单独检查副本。".into());
        }
        let copy = b.prepare_removal(*ws, win)?.ok_or("工作区身份已变化")?;
        b.finish_removal(*ws, Some(copy))
    }
    Ok(())
}

impl Shell {
    pub(super) fn layout_import_panel(
        &self,
        c: &Core,
        m: &mut Panel,
        plan: &ImportPlan,
        page: P,
        scope: Scope,
    ) {
        let Some(old) = plan.legacy() else {
            m.status("没有旧版布局", Tone::Warn);
            return;
        };
        let state = &self.transfer_ui.migration.layout;
        match page {
            P::Home => {
                m.title = "核对旧版布局".into();
                m.badge = format!("选中 {} 组", state.choices.len());
                m.explain("每一组由你单独选择。未选择的保留原样。旧面板侧边仅作参考，临时工具跟随触发位置。",Tone::Subtle);
                m.button("◐", "风格、底色与雪", "预览", show(P::Look));
                m.button(
                    "▤",
                    "工具与布局",
                    format!("{} 套", old.other_layouts.len() + 1),
                    show(P::Tools),
                );
                m.button(
                    "☆",
                    "导航、搜索和网页命令",
                    format!("{} 类", old.navigation.len()),
                    show(P::Links),
                );
                m.button(
                    "⌨",
                    "快捷键、手势和休眠",
                    format!("{} 条快捷键", old.shortcuts.len()),
                    show(P::Keys),
                );
                if old.settings["downloader"]
                    .as_object()
                    .is_some_and(|v| !v.is_empty())
                    || old.settings["personal"]["organize"].is_string()
                    || old.settings["personal"]["bandwidth"].is_number()
                    || old.settings["personal"]["retries"].is_number()
                {
                    m.button("↓", "下载偏好", "单独核对", op(A::DownloadPreferences));
                }
                if !old.workspaces.is_empty() {
                    m.button(
                        "▣",
                        "工作区和页面",
                        format!("{} 区 · {} 页", old.workspaces.len(), old.tabs.len()),
                        show(P::Pages),
                    );
                }
                m.button("◇", "权限与待核对项", "默认停用", show(P::Permissions));
                if !state.choices.is_empty() {
                    m.key("预览实际变化", op(A::Preview))
                }
                if state.can_undo() {
                    m.key("撤销上一次应用", op(A::Undo))
                }
            }
            P::Look => {
                m.title = "风格与配色".into();
                if let Some(s) = old_style(&old.previous_style) {
                    m.label(format!(
                        "原值 {} · 手选来源未知",
                        if s == crate::prefs::Style::Lumen {
                            "炫"
                        } else {
                            "雅"
                        }
                    ));
                    state.option(m, Style)
                } else {
                    m.explain("未识别旧版风格。将保持当前风格。", Tone::Subtle)
                }
                let base = colour(old).map_or("保留原值", |i| BASES[i].0);
                let accent = accent(old).map_or_else(
                    || color_name("保留原值", legacy_accent_rgb(old)),
                    |i| ACCENTS[i].0.to_owned(),
                );
                m.label(format!("{base} · {accent}"));
                state.option(m, Colors);
                let themes = &old.settings["themes"];
                if let Some(n) = themes["count"].as_u64() {
                    let current = themes["current"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .unwrap_or("未识别");
                    m.section(format!("旧版附加主题 · {n}"));
                    m.explain(
                        format!("旧版使用 {current}。未加载图片、代码和主题文件。"),
                        Tone::Subtle,
                    );
                    let (base, accent) = theme_colors(old);
                    if base.is_some() || accent.is_some() {
                        m.label(format!(
                            "底色 {}  ·  强调色 {}",
                            color_name("不替换", base),
                            color_name("不替换", accent)
                        ));
                        state.option(m, ThemeColors);
                        m.explain(
                            "选中时优先使用附加主题中的颜色，缺项沿用上方选择。",
                            Tone::Subtle,
                        )
                    }
                }
                m.label(format!(
                    "旧版雪量 {} · {}",
                    match old.snow_mode.as_str() {
                        "normal" => "正常",
                        "off" => "关闭",
                        "extreme" => "强",
                        _ => "未知",
                    },
                    if old.snow_paused {
                        "暂停"
                    } else {
                        "未暂停"
                    }
                ));
                state.option(m, Snow);
                m.explain("不改壁纸、减少动态和高对比偏好。", Tone::Subtle)
            }
            P::Tools => {
                m.title = "工具布局".into();
                m.section("选择布局副本");
                for (i, v) in std::iter::once(&old.layout)
                    .chain(&old.other_layouts)
                    .enumerate()
                {
                    let name = v["name"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .unwrap_or("当前布局");
                    m.button(
                        if i == state.template { "✓" } else { "○" },
                        name,
                        if i == 0 { "使用中" } else { "模板" },
                        op(A::Template(i)),
                    )
                }
                let Ok(raw) = layout_at(old, state.template) else {
                    return;
                };
                match mapped_layout(c.b.prefs.layout(), old, raw, state, state.template) {
                    Ok(layout) => {
                        m.section("映射结果");
                        m.paragraph(format!(
                            "左侧 · {}\n右侧 · {}\n标题栏 · {}",
                            names(&layout.left),
                            names(&layout.right),
                            names(&layout.title)
                        ));
                        m.paragraph(format!(
                            "固定 · {}\n隐藏 · {}",
                            names(&layout.pinned),
                            names(&layout.hidden)
                        ));
                        m.label(format!(
                            "{} · 标签宽 {} · 书签栏{}",
                            if layout.vertical {
                                "垂直标签"
                            } else {
                                "水平标签"
                            },
                            layout.tabs,
                            if layout.bar { "显示" } else { "隐藏" }
                        ));
                        let conflicts = conflicting_pins(old, raw);
                        if !conflicts.is_empty() {
                            m.section("同时固定与隐藏");
                            m.explain("默认保留旧版明确固定的工具。关闭下方选项可改回隐藏，只影响此布局副本。", Tone::Subtle);
                            for tool in conflicts {
                                m.toggle(
                                    &format!("保留固定 · {}", tool.label()),
                                    layout.pinned.contains(&tool),
                                    op(A::ResolvePin(state.template, tool)),
                                );
                            }
                        }
                        m.explain(
                            "旧版面板默认右侧、AI 侧边与停靠值不改变 5.0 的弹出位置。",
                            Tone::Subtle,
                        );
                        state.option(m, Bar)
                    }
                    Err(e) => m.explain(e, Tone::Warn),
                }
                if !old.other_layouts.is_empty() {
                    state.option(m, AllBars)
                }
            }
            P::Links => {
                m.title = "导航与搜索".into();
                if !old.navigation.is_empty() {
                    state.option(m, Navigation);
                    m.explain(
                        "图标按完整网址匹配。保留当前图标，不请求远程图片。",
                        Tone::Subtle,
                    );
                }
                catalog::preview(&c.b.prefs, old, state, m);
                if !old.panels.is_empty() {
                    state.option(m, Panels);
                }
                if !old.commands.is_empty() || !old.shortcuts.is_empty() {
                    state.option(m, Commands);
                    if !old.shortcuts.is_empty() {
                        m.key("核对快捷键与手势", show(P::Keys));
                    }
                }
                catalog::listing(old, state, m);
            }
            P::Keys => {
                m.title = "快捷键、手势和休眠".into();
                if !old.shortcuts.is_empty() || !old.commands.is_empty() {
                    state.option(m, Commands);
                    m.explain("将检查应用内快捷键冲突。全局组合需另行启用。普通网页命令转换为导航或搜索别名。",Tone::Subtle);
                }
                let personal = &old.settings["personal"];
                if personal["doubleClose"].is_boolean()
                    || personal["rightClose"].is_boolean()
                    || personal["wheel"].is_boolean()
                    || personal["gestures"]
                        .as_object()
                        .is_some_and(|v| !v.is_empty())
                {
                    state.option(m, Hands);
                    for (field, title) in [
                        ("doubleClose", "双击关闭"),
                        ("rightClose", "右键关闭"),
                        ("wheel", "滚轮切换"),
                        ("superDrag", "超级拖拽"),
                    ] {
                        if let Some(value) = personal[field].as_bool() {
                            m.label(format!("{title} · {}", on(value)));
                        }
                    }
                    m.explain("应用手势映射时保留现有手势总开关。若双击关闭与再次点击返回上一标签冲突，应用前会说明调整。",Tone::Subtle);
                }
                let h = &old.settings["hibernation"];
                if h.is_object() {
                    match sleep_minutes(h) {
                        Ok(minutes) => {
                            state.option(m, Sleep);
                            m.label(if minutes == 0 {
                                "自动休眠已关闭".into()
                            } else {
                                format!("旧版设置 · {minutes} 分钟")
                            });
                        }
                        Err(message) => m.explain(message, Tone::Warn),
                    }
                }
                if !old.shortcuts.is_empty() {
                    let total = old.shortcuts.len().div_ceil(10);
                    let at = state.keys.min(total - 1);
                    m.section(format!("旧快捷键 · 第 {} / {total} 页", at + 1));
                    if at > 0 {
                        m.key("上一页", op(A::KeyPage(at - 1)));
                    }
                    if at + 1 < total {
                        m.key("下一页", op(A::KeyPage(at + 1)));
                    }
                    for row in old.shortcuts.iter().skip(at * 10).take(10) {
                        let status = if row["enabled"] == false {
                            "停用"
                        } else {
                            "启用"
                        };
                        let key = row["currentKey"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .unwrap_or("未分配");
                        m.label(format!(
                            "{} · {key} · {status}",
                            row["id"].as_str().unwrap_or_default()
                        ));
                    }
                }
            }
            P::Pages => session::preview(&c.b, old, state, m),
            P::Rules => state.rules.list(m, old),
            P::SubmitRules => state.rules.preview(m, c, scope),
            P::Permissions => {
                m.title = "待核对权限".into();
                m.explain(
                    "账号、API 凭据和代理订阅需重新授权。脚本、全局快捷键、自动规则及扩展不自动生效。",
                    Tone::Warn,
                );
                if !old.rules.is_empty() {
                    m.button(
                        "▷",
                        "逐条核对旧规则",
                        format!("{} 条", old.rules.len()),
                        show(P::Rules),
                    );
                }
                services::inventory(m, old);
                if old.has_sealed_profiles {
                    if let Some(refs) = &old.account_refs {
                        m.section(format!("旧版 AI 配置引用 · {} 个", refs.len()));
                        for (index, reference) in refs.iter().enumerate() {
                            if let Some(prefix) = reference.get(..12) {
                                m.label(format!("配置 {} · {prefix} · 待重新授权", index + 1));
                            }
                        }
                    } else {
                        m.status("无法核对配置引用，原文件保留", Tone::Warn)
                    }
                    m.explain(
                        "短码取自原配置编号的摘要，仅供对照。未解密或复制账户内容，不能据此调用服务。",
                        Tone::Subtle,
                    )
                }
                if old.has_sealed_passwords {
                    m.explain(
                        "检测到旧版密码库。只确认文件存在，未读取网址、用户名或密文。",
                        Tone::Subtle,
                    )
                }
                let sleep = &old.settings["hibernation"];
                if sleep.is_object() {
                    m.section("休眠设置");
                    let enabled = match sleep["enabled"].as_bool() {
                        Some(true) => "开启",
                        Some(false) => "关闭",
                        None => "未知",
                    };
                    let timeout = sleep["timeoutMinutes"]
                        .as_u64()
                        .filter(|n| (1..=1440).contains(n))
                        .map(|n| format!("{n} 分钟"))
                        .unwrap_or_else(|| "时间未知".into());
                    let exceptions = sleep["exceptions"].as_u64().unwrap_or(0);
                    m.label(format!("原值 {enabled} · {timeout} · {exceptions} 条例外"));
                    m.explain(
                        "不迁移例外网址。旧版会话页面将暂停联网，首次打开时再检查。",
                        Tone::Subtle,
                    )
                }
                if !old.download_sites.is_empty() {
                    m.section(format!(
                        "待重新选择下载目录的站点 · {}",
                        old.download_sites.len()
                    ));
                    for host in &old.download_sites {
                        m.label(host)
                    }
                }
                m.label(format!(
                    "扩展 {} · 脚本 {} · 快捷键 {} · 规则 {}",
                    old.extension_ids.len(),
                    old.script_ids.len(),
                    old.shortcuts.len(),
                    old.rules.len()
                ));
                for id in &old.extension_ids {
                    m.paragraph(format!("扩展  {id}"))
                }
                for id in &old.script_ids {
                    m.paragraph(format!("脚本  {id}"))
                }
                if !old.shortcuts.is_empty() {
                    m.key("核对应用内快捷键", show(P::Keys))
                }
                m.explain(
                    "旧扩展和脚本需从可信来源重新安装。网页数据需重新登录。内核缓存不迁移。",
                    Tone::Subtle,
                );
            }
            P::Approve => {
                m.title = "应用前核对".into();
                let Some(draft) = &state.draft else {
                    m.status("请返回重新预览", Tone::Warn);
                    return;
                };
                let before = &draft.before;
                let after = &draft.after;
                if !no_conflict(&c.b.prefs, before) {
                    m.explain("其他操作已更改设置，请返回重新预览。", Tone::Warn);
                    return;
                }
                m.label(format!(
                    "风格 · {}   底色 · {}",
                    if after.style == crate::prefs::Style::Lumen {
                        "炫"
                    } else {
                        "雅"
                    },
                    color_name(BASES[after.base].0, after.base_rgb)
                ));
                m.label(format!(
                    "强调色 · {}   雪量 · {}",
                    color_name(ACCENTS[after.accent].0, after.accent_rgb),
                    after.snow
                ));
                m.paragraph(format!(
                    "导航分类 {} → {}\n图标 {} → {}\n自定义引擎 {} → {}\n默认搜索 {} → {}\n快捷词 {} → {}\n网页面板 {} → {}\n布局 {} → {}",
                    before.categories.len(),
                    after.categories.len(),
                    before.icons.len(),
                    after.icons.len(),
                    before.engines.len(),
                    after.engines.len(),
                    catalog::current(before),
                    catalog::current(after),
                    before.aliases.len(),
                    after.aliases.len(),
                    before.sites.len(),
                    after.sites.len(),
                    before.layouts.len(),
                    after.layouts.len()
                ));
                for msg in &draft.notes {
                    m.explain(msg, Tone::Subtle)
                }
                m.explain("提交时再次比对源文件和当前设置。本窗口可撤销最近一次应用，工作区副本进入可恢复列表。",Tone::Warn);
                m.key("核对后应用", op(A::Apply))
            }
        }
        if !matches!(page, P::Home | P::Approve | P::Rules | P::SubmitRules) {
            m.key("返回布局选择", action(TransferAction::Back));
            if !state.choices.is_empty() {
                m.key("预览实际变化", op(A::Preview))
            }
        }
    }
    pub(super) fn layout_import_action(
        &mut self,
        c: &mut Core,
        l: &Layer,
        op: A,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let state = &mut self.transfer_ui.migration;
        match op {
            A::DownloadPreferences => {
                let plan = state.source()?;
                self.legacy_download_options(c, l, plan, w, cx)?
            }
            A::Toggle(g) => {
                if !state.layout.choices.remove(&g) {
                    state.layout.choices.insert(g);
                    if matches!(g, Navigation | Search | Panels | Commands) {
                        state.layout.listing = Some((g, 0));
                    }
                } else if g == Search {
                    state.layout.engine = SearchChoice::Current;
                }
                state.layout.draft = None
            }
            A::Engine(choice) => {
                if !state.layout.choices.contains(&Search) {
                    return Err("请先选择搜索引擎与快捷词".into());
                }
                state.layout.engine = choice;
                state.layout.draft = None
            }
            A::Space(at, page) => {
                state.layout.space = at;
                state.layout.entries = page;
                self.reset_transfer_scroll(TOOL, 0.);
            }
            A::Catalog(group, page) => {
                state.layout.listing = Some((group, page));
                self.reset_transfer_scroll(TOOL, 0.);
            }
            A::Omit(index) => {
                if !state.layout.choices.contains(&Pages) {
                    return Err("请先选择恢复工作区".into());
                }
                if !state.layout.omit.remove(&index) {
                    state.layout.omit.insert(index);
                }
                state.layout.draft = None;
            }
            A::Template(i) => {
                state.layout.template = i;
                state.layout.draft = None
            }
            A::ResolvePin(i, tool) => {
                let plan = state.source()?;
                let old = plan.legacy().ok_or("未找到旧布局")?;
                if state.layout.template != i
                    || !conflicting_pins(old, layout_at(old, i)?).contains(&tool)
                {
                    return Err("该工具已无冲突，请返回重新核对".into());
                }
                if !state.layout.hide_conflicts.remove(&(i, tool)) {
                    state.layout.hide_conflicts.insert((i, tool));
                }
                state.layout.draft = None;
            }
            A::KeyPage(offset) => {
                state.layout.keys = offset;
                self.reset_transfer_scroll(TOOL, 0.);
            }
            A::Rule(i) => state.layout.rules.toggle(i)?,
            A::RulePage(n) => {
                state.layout.rules.turn(n)?;
                self.reset_transfer_scroll(TOOL, 0.);
            }
            A::ApplyRules => {
                services::allowed(c, owner(l.target))?;
                state.layout.rules.checked()?;
                let plan = state.source()?;
                self.transfer_work(c, TOOL, l.target, move |_| {
                    plan.verify().map_err(detail)?;
                    Ok(Update::Transfer(json!({"action":"legacy-rules"})))
                })?;
            }
            A::Preview => {
                let plan = state.source()?;
                let old = plan.legacy().ok_or("未找到旧布局")?;
                let mut draft = compose(&c.b.prefs, old, &state.layout)?;
                session::Plan::prepare(&c.b, old, &state.layout, &mut draft)?;
                state.layout.draft = Some(draft);
                self.enter_transfer(TOOL, page_is(P::Approve));
                self.for_shell(w, cx)
            }
            A::Apply => {
                ensure_layout_available(c)?;
                let plan = state.source()?;
                let draft = state.layout.draft.as_ref().ok_or("请重新核对布局")?;
                if !no_conflict(&c.b.prefs, &draft.before) {
                    return Err("当前偏好已变化，请重新核对".into());
                }
                self.transfer_work(c, TOOL, l.target, move |_| {
                    plan.verify().map_err(detail)?;
                    Ok(Update::Transfer(json!({"action":"layout"})))
                })?
            }
            A::Undo => {
                ensure_layout_available(c)?;
                let undo = state.layout.undo.as_ref().ok_or("没有可撤销的配置")?;
                if !no_conflict(&c.b.prefs, &undo.after) {
                    return Err("偏好已另行更改，撤销会覆盖新内容。原配置保留。".into());
                }
                let mut candidate = c.b.clone();
                rollback_spaces(&mut candidate, &undo.copied, self.id)?;
                candidate.prefs = undo.before.clone();
                candidate
                    .prefs
                    .recent_tools
                    .clone_from(&c.b.prefs.recent_tools);
                commit_preferences(c, candidate)?;
                for (workspace, _) in &undo.copied {
                    c.lab_revoke_workspace(*workspace);
                    c.transfer_revoke_workspace(*workspace)
                }
                state.layout.undo = None;
                state.layout.reset();
                self.enter_transfer(TOOL, Page::Home);
                self.transfer_ui.set(
                    TOOL,
                    Tone::Good,
                    "已撤销旧布局。页面副本可在已移除工作区中查找。",
                )
            }
        }
        Ok(())
    }
    pub(super) fn layout_rules_result(&mut self, c: &mut Core, t: Target) -> Fallible<String> {
        if self.transfer_ui.page(TOOL) != page_is(P::SubmitRules) || !self.permits_target(c, t) {
            return Err("规则确认已失效，请重新核对".into());
        }
        let scope = owner(t);
        services::allowed(c, scope)?;
        let rules = &mut self.transfer_ui.migration.layout.rules;
        let raw = rules.checked()?;
        let count = c.lab_import_rules(scope, &raw)?;
        rules.clear();
        if !self.leave_transfer(TOOL) || self.transfer_ui.page(TOOL) != page_is(P::Rules) {
            self.enter_transfer(TOOL, Page::Home);
        }
        Ok(if count == 0 {
            "全部规则已存在，原状态保留".into()
        } else {
            format!("新增 {count} 条停用规则。可在规则中心撤销")
        })
    }

    pub(super) fn layout_import_result(
        &mut self,
        c: &mut Core,
        t: Target,
        _data: &Value,
    ) -> Fallible<String> {
        if self
            .visible_layer()
            .is_none_or(|l| l.what.tool() != Some(TOOL) || l.target != t)
            || self.transfer_ui.page(TOOL) != page_is(P::Approve)
        {
            return Err("预览已关闭，未更改布局".into());
        }
        let state = &mut self.transfer_ui.migration;
        let plan = state.source()?;
        let draft = state.layout.draft.as_ref().ok_or("请先核对差异")?;
        if !no_conflict(&c.b.prefs, &draft.before) {
            return Err("布局已另行更改，没有覆盖。请重新预览。".into());
        }
        let mut candidate = c.b.clone();
        candidate.prefs = draft.after.clone();
        candidate
            .prefs
            .recent_tools
            .clone_from(&c.b.prefs.recent_tools);
        let copied = if let Some(spaces) = &draft.spaces {
            spaces.apply(
                &mut candidate,
                plan.legacy().ok_or("没有旧版页面")?,
                &state.layout,
                self.id,
            )?
        } else {
            Vec::new()
        };
        commit_preferences(c, candidate)?;
        state.layout.undo = Some(Applied {
            before: draft.before.clone(),
            after: c.b.prefs.clone(),
            copied,
        });
        state.layout.reset();
        self.enter_transfer(TOOL, Page::Home);
        Ok("已应用选择并提交保存。工作区、面板和授权未被自动切换。".into())
    }
}

fn ensure_layout_available(c: &Core) -> Fallible {
    if c.skin.saving() {
        return Err("另一个显示配置正在保存，完成后可再次核对布局。".into());
    }
    Ok(())
}
fn commit_preferences(c: &mut Core, candidate: Browser) -> Fallible {
    ensure_layout_available(c)?;
    let _ = Browser::parse(&serde_json::to_string(&candidate.snapshot()).map_err(detail)?)?;
    let before = std::mem::replace(&mut c.b, candidate);
    c.changed();
    if let Err(e) = c.flush() {
        c.b = before;
        c.changed();
        return Err(e);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn import_does_not_spread_existing_layout_overrides() {
        let mut p = Prefs {
            base_rgb: Some(0x133a52),
            accent_rgb: Some(0xdda734),
            ..Prefs::default()
        };
        p.current_mut().variant = Some(Default::default());
        p.current_mut().docks.insert(Tool::Downloads, Side::Right);
        p.current_mut().dock_widths.insert(Tool::Downloads, 525);
        let mut legacy = LegacyLayout {
            settings: json!({"themeColor":"violet","appearance":{"accentColor":"#91cefa"}}),
            theme: "ocean".into(),
            layout: json!({"name":"原工具布局"}),
            ..Default::default()
        };
        let state = LayoutState {
            choices: HashSet::from([Colors, Bar]),
            ..Default::default()
        };
        let draft = compose(&p, &legacy, &state).unwrap();
        assert_eq!(draft.before, p);
        assert_eq!(draft.after.base_rgb, None);
        assert_eq!(draft.after.accent_rgb, None);
        assert_eq!(draft.after.accent, 1);
        assert_eq!(draft.after.layouts[p.layout], *p.layout());
        assert!(draft.after.layout().variant.is_none());
        assert!(draft.after.layout().docks.is_empty());
        assert!(draft.after.layout().dock_widths.is_empty());
        legacy.settings["themeColor"] = Value::Null;
        assert_eq!(
            compose(&p, &legacy, &state).unwrap().after.accent_rgb,
            Some(0x91cefa)
        );
        legacy.settings["appearance"]["accentColor"] = json!("#91111111");
        assert_eq!(
            compose(&p, &legacy, &state).unwrap().after.accent_rgb,
            p.accent_rgb
        );
    }
    #[test]
    fn addon_palette_is_explicit_and_only_valid_channels_supersede_presets() {
        let p = Prefs {
            accent_rgb: Some(0x123456),
            ..Prefs::default()
        };
        let mut legacy = LegacyLayout {
            settings: json!({"themeColor":"violet","themes":{"base_rgb":0x203142,"accent_rgb":0x01000000}}),
            theme: "ocean".into(),
            ..Default::default()
        };
        let mut state = LayoutState {
            choices: HashSet::from([ThemeColors]),
            ..Default::default()
        };
        let only = compose(&p, &legacy, &state).unwrap();
        assert_eq!(only.after.base_rgb, Some(0x203142));
        assert_eq!(only.after.accent_rgb, p.accent_rgb);
        state.choices.insert(Colors);
        let both = compose(&p, &legacy, &state).unwrap();
        assert_eq!(both.after.base_rgb, Some(0x203142));
        assert_eq!(both.after.accent_rgb, None);
        assert_eq!(both.after.accent, 1);
        assert!(
            both.notes
                .iter()
                .any(|n| n.contains("附加主题的可用纯色优先"))
        );
        state.choices.remove(&ThemeColors);
        legacy.settings["themes"]["accent_rgb"] = json!(0x41e2fa);
        let defaults = compose(&p, &legacy, &state).unwrap();
        assert_eq!(defaults.after.base_rgb, None);
        assert_eq!(defaults.after.accent_rgb, None);
        assert_eq!(defaults.after.style, p.style);
    }
    #[test]
    fn gesture_and_sleep_review_preserve_permissions_and_competing_click_choices() {
        let mut p = Prefs {
            double_close: false,
            previous_click: true,
            ..Default::default()
        };
        p.hands.gestures = false;
        let old = LegacyLayout {
            settings: json!({"personal":{"doubleClose":true,"rightClose":true,
                "wheel":true,"superDrag":true,"gestures":{"L":"goBack","D":"newTab"}},
                "hibernation":{"enabled":true,"timeoutMinutes":30,"exceptions":0}}),
            ..Default::default()
        };
        let state = LayoutState {
            choices: HashSet::from([Hands, Sleep]),
            ..Default::default()
        };
        let draft = compose(&p, &old, &state).unwrap();
        assert_eq!(draft.before, p);
        assert!(draft.after.double_close && !draft.after.previous_click);
        assert!(draft.after.hands.right_close && draft.after.hands.wheel_tabs);
        assert!(!draft.after.hands.gestures);
        assert_eq!(draft.after.desktop_key, p.desktop_key);
        assert_eq!(draft.after.idle_minutes, 30);
        assert!(
            sleep_minutes(&json!({"enabled":true,"exceptions":2,"timeoutMinutes":30})).is_err()
        );
        assert_eq!(sleep_minutes(&json!({"enabled":false})).unwrap(), 0);
    }
    #[test]
    fn explicit_legacy_toolbar_wins_over_implicit_current_pins() {
        let old = LegacyLayout {
            settings: json!({"toolbar":{"downloadsButton":false,"snifferButton":false}}),
            layout: json!({"hidden":["media"],"titleHidden":["media"],"order":["downloads","media"]}),
            ..Default::default()
        };
        let prefs = Prefs::default();
        let current = prefs.layout();
        assert!(current.pinned.contains(&Tool::Downloads));
        let mapped = mapped_layout(current, &old, &old.layout, &LayoutState::default(), 0).unwrap();
        assert!(mapped.valid());
        assert_eq!(mapped.hidden.len(), 2);
        for tool in [Tool::Sniff, Tool::Downloads] {
            assert!(mapped.hidden.contains(&tool));
            assert!(!mapped.pinned.contains(&tool));
            assert!(!mapped.left.contains(&tool) && !mapped.right.contains(&tool));
        }
        let pinned = mapped_layout(
            current,
            &old,
            &json!({"pins":["downloads","media"]}),
            &LayoutState::default(),
            0,
        )
        .unwrap();
        assert!(pinned.hidden.is_empty());
        assert_eq!(pinned.pinned, [Tool::Downloads, Tool::Sniff]);
    }

    #[test]
    fn old_global_edges_and_collisions_never_pin_a_panel() {
        let old = LegacyLayout {
            layout: json!({"panelSide":"right","aiSide":"right","aiDock":true,"order":["downloads","media","proxy","downloads"],
                "hidden":["downloads","proxy"],"pins":["downloads","media"],"sidebarSide":"left"}),
            ..Default::default()
        };
        let p = Prefs::default();
        let mut state = LayoutState::default();
        assert_eq!(conflicting_pins(&old, &old.layout), [Tool::Downloads]);
        state.hide_conflicts.insert((1, Tool::Downloads));
        let hidden = mapped_layout(p.layout(), &old, &old.layout, &state, 1).unwrap();
        assert!(hidden.hidden.contains(&Tool::Downloads));
        assert!(!hidden.pinned.contains(&Tool::Downloads));
        assert!(hidden.pinned.contains(&Tool::Sniff));
        // Another template's explicit preference is unaffected.
        let out = mapped_layout(p.layout(), &old, &old.layout, &state, 0).unwrap();
        assert!(out.valid());
        assert!(out.pinned.contains(&Tool::Downloads));
        assert!(out.right.contains(&Tool::Sniff));
        assert!(!out.left.contains(&Tool::Proxy));
        assert!(!out.hidden.contains(&Tool::Downloads));
        assert_eq!(out.sidebar, Side::Left);
        assert_eq!(out.dock_width, p.layout().dock_width)
    }
    #[test]
    fn old_session_is_paused_and_undo_preserves_original() {
        let mut b = Browser::default();
        let old = LegacyLayout {
            workspaces: vec![
                zhi_data::LegacyWorkspace {
                    id: "a".into(),
                    name: "甲".into(),
                    ..Default::default()
                },
                zhi_data::LegacyWorkspace {
                    id: "b".into(),
                    name: "乙".into(),
                    ..Default::default()
                },
            ],
            tabs: vec![zhi_data::LegacyTab {
                workspace: "a".into(),
                url: "https://example.invalid/page".into(),
                pinned: true,
                scroll_y: 93,
                ..Default::default()
            }],
            ..Default::default()
        };
        let state = LayoutState {
            choices: HashSet::from([Pages]),
            ..Default::default()
        };
        let mut draft = compose(&b.prefs, &old, &state).unwrap();
        session::Plan::prepare(&b, &old, &state, &mut draft).unwrap();
        let plan = draft.spaces.unwrap();
        let added = plan.apply(&mut b, &old, &state, 1).unwrap();
        let env = b.space(added[0].0).unwrap().environment;
        assert_eq!(b.active, 1);
        assert_ne!(env, 1);
        assert_eq!(b.space(added[1].0).unwrap().environment, env);
        assert_eq!(b.env(env).unwrap().proxy, "pause");
        assert!(b.tabs.iter().all(|t| !t.live()));
        assert!(
            b.tabs
                .iter()
                .any(|t| t.scroll == 93 && t.tier == Tier::Pinned)
        );
        assert_eq!(b.in_space(added[0].0).count(), 1);
        assert_eq!(b.in_space(added[1].0).count(), 1);
        assert!(plan.apply(&mut b.clone(), &old, &state, 1).is_err());
        rollback_spaces(&mut b, &added, 1).unwrap();
        assert_eq!(b.workspaces.len(), 1);
        assert_eq!(b.recycled.len(), 2);
        let mut again = compose(&b.prefs, &old, &state).unwrap();
        assert!(session::Plan::prepare(&b, &old, &state, &mut again).is_err());
        Browser::parse(&serde_json::to_string(&b.snapshot()).unwrap()).unwrap();
    }
}
