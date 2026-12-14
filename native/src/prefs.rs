use crate::navigation::{self, Category, ENGINES, Link};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

pub const DEFAULT_ACCENT: usize = 7;
pub const BASES: [(&str, u32); 7] = [
    ("深空黑", 0x14151d),
    ("深海蓝", 0x122137),
    ("星云紫", 0x271e37),
    ("墨绿森林", 0x122b26),
    ("炭烧灰", 0x292622),
    ("素白", 0x343847),
    ("苹果", 0x1c1c1e),
];
pub const ACCENTS: [(&str, u32); 8] = [
    ("靛蓝", 0x8697ff),
    ("紫罗兰", 0xba8eff),
    ("玫瑰", 0xff84a6),
    ("青碧", 0x56cec4),
    ("琥珀", 0xffc45b),
    ("翡翠", 0x54dfa3),
    ("天蓝", 0x84ceff),
    ("绯红", 0xdc2626),
];
pub const CODE_FONTS: [&str; 4] = ["Consolas", "Cascadia Mono", "Courier New", "Lucida Console"];
pub const FONTS: [&str; 6] = [
    "Microsoft YaHei UI",
    "Microsoft YaHei",
    "DengXian",
    "KaiTi",
    "SimSun",
    "Segoe UI",
];
pub const SPACE_COLORS: [u32; 8] = [
    0x5858ac, 0x127d7d, 0x7658b6, 0xb55077, 0x975632, 0x266baf, 0x34764f, 0x933e52,
];
pub const ICONS: [&str; 10] = ["🏠", "💼", "📖", "🎧", "🌸", "🪐", "☕", "🦊", "💡", "🎨"];
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Tool {
    Menu,
    Back,
    Forward,
    Quick,
    Reload,
    Home,
    Command,
    Screenshot,
    Note,
    Proxy,
    Dark,
    Translate,
    Read,
    Star,
    Bookmarks,
    History,
    Downloads,
    Sniff,
    Ai,
    Split,
    WebPanel,
    Scripts,
    Extensions,
    Theme,
    Style,
    Settings,
    Private,
    More,
    Tasks,
    Agent,
    Library,
    Performance,
    Privacy,
    Help,
    Filter,
    Find,
    Print,
    Dev,
    Sound,
    Media,
    Clipboard,
    Windows,
    Tabs,
    Layout,
    Time,
    Import,
    Rules,
    Passwords,
}
impl Tool {
    pub fn label(self) -> &'static str {
        use Tool::*;
        match self {
            Menu => "超级菜单",
            Back => "后退",
            Forward => "前进",
            Quick => "闪电快查",
            Reload => "刷新或停止",
            Home => "主页",
            Command => "命令面板",
            Screenshot => "截图",
            Note => "快捷笔记",
            Proxy => "代理线路",
            Dark => "网页暗色",
            Translate => "翻译",
            Read => "阅读",
            Star => "收藏此页",
            Bookmarks => "书签",
            History => "历史",
            Downloads => "下载",
            Sniff => "资源嗅探",
            Ai => "AI 助手",
            Split => "分屏对照",
            WebPanel => "网页面板",
            Scripts => "用户脚本",
            Extensions => "扩展",
            Theme => "主题",
            Style => "炫与雅",
            Settings => "设置",
            Private => "新建无痕标签",
            More => "更多工具",
            Tasks => "任务中心",
            Agent => "Agent 授权",
            Library => "资料库",
            Performance => "性能与休眠",
            Privacy => "隐私中心",
            Help => "关于与帮助",
            Filter => "广告拦截",
            Find => "页内查找",
            Print => "打印",
            Dev => "开发者工具",
            Sound => "静音或恢复",
            Media => "视频与画中画",
            Clipboard => "复制链接",
            Windows => "窗口与查阅",
            Tabs => "管理标签",
            Layout => "布局与工具",
            Time => "工作现场",
            Import => "导入与备份",
            Rules => "个人规则",
            Passwords => "站点凭据",
        }
    }
    pub fn icon(self) -> &'static str {
        use Tool::*;
        match self {
            Menu => "☰",
            Back => "←",
            Forward => "→",
            Quick => "ϟ",
            Reload => "↻",
            Home => "⌂",
            Command => "⌘",
            Screenshot => "⛶",
            Note => "笔",
            Proxy => "🛡",
            Dark => "☾",
            Translate => "译",
            Read => "读",
            Star => "☆",
            Bookmarks => "▤",
            History => "◷",
            Downloads => "↓",
            Sniff => "▷",
            Ai => "✧",
            Split => "◫",
            WebPanel => "⊞",
            Scripts => "⌗",
            Extensions => "🧩",
            Theme => "🎨",
            Style => "炫",
            Settings => "⚙",
            Private => "◐",
            More => "···",
            Tasks => "☑",
            Agent => "A",
            Library => "册",
            Performance => "◴",
            Privacy => "锁",
            Help => "ⓘ",
            Filter => "盾",
            Find => "⌕",
            Print => "印",
            Dev => "〈〉",
            Sound => "♫",
            Media => "▶",
            Clipboard => "链",
            Windows => "▱",
            Tabs => "页",
            Layout => "▥",
            Time => "续",
            Import => "⇄",
            Rules => "规",
            Passwords => "钥",
        }
    }
    pub fn shortcut(self) -> &'static str {
        use Tool::*;
        match self {
            Back => "Alt+←",
            Forward => "Alt+→",
            Reload => "Ctrl+R",
            Home => "Alt+Home",
            Command => "Ctrl+K",
            Screenshot => "Alt+A",
            Note => "Alt+N",
            Proxy => "Alt+P",
            Dark => "Alt+D",
            Translate => "Alt+T",
            Read => "Alt+R",
            Star => "Ctrl+D",
            Bookmarks => "Ctrl+Shift+O",
            History => "Ctrl+H",
            Downloads => "Ctrl+J",
            Ai => "Alt+I",
            Settings => "Ctrl+,",
            Private => "Ctrl+Shift+N",
            Find => "Ctrl+F",
            Print => "Ctrl+P",
            Dev => "F12",
            Tabs => "Ctrl+Shift+A",
            Split => "Ctrl+\\",
            Agent => "Ctrl+Shift+G",
            Style => "Alt+Y",
            _ => "",
        }
    }
}
pub const TITLE: &[Tool] = &[
    Tool::Private,
    Tool::Theme,
    Tool::Extensions,
    Tool::Style,
    Tool::Settings,
    Tool::Menu,
];
pub const LEFT: &[Tool] = &[
    Tool::Menu,
    Tool::Back,
    Tool::Forward,
    Tool::Quick,
    Tool::Reload,
    Tool::Home,
    Tool::Command,
    Tool::Screenshot,
    Tool::Note,
    Tool::Proxy,
];
pub const RIGHT: &[Tool] = &[
    Tool::Dark,
    Tool::Translate,
    Tool::Read,
    Tool::Star,
    Tool::Bookmarks,
    Tool::History,
    Tool::Downloads,
    Tool::Sniff,
    Tool::Split,
    Tool::Ai,
    Tool::Agent,
    Tool::Tasks,
];
pub const OTHER: &[Tool] = &[
    Tool::WebPanel,
    Tool::Scripts,
    Tool::Library,
    Tool::Time,
    Tool::Windows,
    Tool::Tabs,
    Tool::Layout,
    Tool::Performance,
    Tool::Privacy,
    Tool::Filter,
    Tool::Find,
    Tool::Sound,
    Tool::Media,
    Tool::Clipboard,
    Tool::Print,
    Tool::Dev,
    Tool::Import,
    Tool::Rules,
    Tool::Passwords,
    Tool::Help,
];

pub fn all_tools() -> Vec<Tool> {
    let mut seen = HashSet::new();
    LEFT.iter()
        .chain(RIGHT)
        .chain(TITLE)
        .chain(OTHER)
        .copied()
        .filter(|t| seen.insert(*t))
        .collect()
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
pub enum Style {
    #[default]
    Lumen,
    Elegant,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
pub enum Side {
    #[default]
    Left,
    Right,
}
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Layout {
    pub variant: Option<crate::theme::Look>,
    pub dock_widths: HashMap<Tool, u16>,
    pub docks: HashMap<Tool, Side>,
    pub name: String,
    pub vertical: bool,
    pub sidebar: Side,
    pub rail: u16,
    pub tabs: u16,
    pub more: Vec<Tool>,
    pub left: Vec<Tool>,
    pub right: Vec<Tool>,
    pub title: Vec<Tool>,
    pub pinned: Vec<Tool>,
    pub hidden: Vec<Tool>,
    pub independent: bool,
    pub bar: bool,
    pub bar_height: u16,
    pub address: u16,
    pub dock_width: u16,
    pub home_left: bool,
    pub show_links: bool,
    pub show_clock: bool,
    pub immersive: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hide_on_web: bool,
}
impl Default for Layout {
    fn default() -> Self {
        Self {
            variant: None,
            dock_widths: HashMap::new(),
            docks: HashMap::new(),
            name: "我的日常".into(),
            vertical: false,
            sidebar: Side::Left,
            rail: 202,
            tabs: 320,
            more: vec![],
            left: LEFT.to_vec(),
            right: RIGHT.to_vec(),
            title: TITLE.to_vec(),
            pinned: vec![Tool::Proxy, Tool::Downloads],
            hidden: vec![],
            independent: true,
            bar: true,
            bar_height: 32,
            address: 0,
            dock_width: 388,
            home_left: false,
            show_links: true,
            show_clock: true,
            immersive: false,
            hide_on_web: false,
        }
    }
}
impl Layout {
    pub fn presets() -> Vec<Layout> {
        use Tool::*;
        vec![
            Self::default(),
            Self {
                name: "工作".into(),
                vertical: true,
                tabs: 180,
                pinned: vec![Note, Screenshot, Bookmarks, Downloads],
                ..Self::default()
            },
            Self {
                name: "娱乐".into(),
                pinned: vec![Media, Sniff, Downloads, Split],
                independent: false,
                bar: false,
                right: [&[Media][..], RIGHT].concat(),
                ..Self::default()
            },
            Self {
                name: "AI 研究".into(),
                pinned: vec![Ai, Translate, Read, Note],
                dock_width: 444,
                ..Self::default()
            },
            Self {
                name: "专注阅读".into(),
                bar: false,
                independent: false,
                left: vec![Menu, Back, Forward, Reload, Home, Read],
                right: vec![Note, Translate, Star],
                pinned: vec![Read, Note],
                ..Self::default()
            },
        ]
    }
    pub fn place(&mut self, t: Tool, side: Option<Side>, pin: bool, hidden: bool) {
        if [Tool::More, Tool::Back, Tool::Menu].contains(&t) {
            return;
        }
        for list in [
            &mut self.left,
            &mut self.right,
            &mut self.pinned,
            &mut self.hidden,
            &mut self.title,
            &mut self.more,
        ] {
            list.retain(|v| *v != t);
        }
        if hidden {
            self.hidden.push(t);
            return;
        }
        if let Some(s) = side {
            match s {
                Side::Left => self.left.push(t),
                Side::Right => self.right.insert(0, t),
            }
            if pin {
                self.pinned.insert(0, t)
            }
        } else {
            self.more.push(t)
        }
    }
    pub fn valid(&self) -> bool {
        let unique = |v: &Vec<Tool>| v.len() == v.iter().collect::<HashSet<_>>().len();
        self.variant.as_ref().is_none_or(crate::theme::Look::valid)
            && self.dock_widths.values().all(|v| (312..=980).contains(v))
            && !self.name.trim().is_empty()
            && self.name.len() < 160
            && !self.name.chars().any(char::is_control)
            && self.address <= 2000
            && unique(&self.left)
            && unique(&self.right)
            && unique(&self.title)
            && unique(&self.more)
            && unique(&self.pinned)
            && self.left.contains(&Tool::Back)
            && !self.hidden.contains(&Tool::Back)
            && self.left.iter().all(|v| !self.right.contains(v))
            && self.more.iter().all(|v| {
                !self.hidden.contains(v)
                    && !self.left.contains(v)
                    && !self.right.contains(v)
                    && !self.title.contains(v)
            })
            && self
                .pinned
                .iter()
                .all(|v| self.left.contains(v) || self.right.contains(v))
            && (28..=52).contains(&self.bar_height)
            && (160..=500).contains(&self.rail)
            && (116..=460).contains(&self.tabs)
            && (312..=980).contains(&self.dock_width)
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Prefs {
    // This field must deserialize as false only for snapshots written before
    // the factory palette was corrected. Re-selecting sky is persistent.
    #[serde(default)]
    pub palette_updated: bool,
    pub quick_menu: Vec<crate::center::Favorite>,
    pub context_menu: Vec<u8>,
    pub hands: crate::spaces::Interaction,
    pub shortcuts: crate::shortcuts::Bindings,
    pub lookup: crate::search::Options,
    pub style: Style,
    pub base_rgb: Option<u32>,
    pub accent_rgb: Option<u32>,
    pub base: usize,
    pub accent: usize,
    pub dark: bool,
    pub system: bool,
    pub density: usize,
    pub font: usize,
    pub contrast: bool,
    pub solid: bool,
    pub reduced: bool,
    pub snow: u8,
    pub paused: bool,
    pub banks: u8,
    pub glass: u8,
    pub wallpaper: Option<String>,
    pub engines: Vec<Link>,
    pub icons: HashMap<String, String>,
    pub engine: usize,
    pub aliases: Vec<Link>,
    pub categories: Vec<Category>,
    pub layouts: Vec<Layout>,
    pub layout: usize,
    pub tray: bool,
    pub idle_exit_secs: u32,
    pub continue_downloads_on_lock: bool,
    pub quick_new: bool,
    pub start: Option<String>,
    pub restore: bool,
    pub background: bool,
    pub close_last: bool,
    pub double_close: bool,
    pub previous_click: bool,
    pub pressure_sleep: bool,
    pub idle_minutes: u32,
    pub archive_hours: u32,
    pub desktop_key: bool,
    pub filter: Vec<String>,
    pub exceptions: Vec<String>,
    pub site_zoom: HashMap<String, u32>,
    pub recent_tools: Vec<Tool>,
    pub sites: Vec<Link>,
    pub local_stats: bool,
    pub code_font: usize,
    pub note_font: usize,
    pub reader_tint: u8,
    pub reader_font: usize,
    pub reader_size: u16,
    pub line_height: u16,
    pub reader_width: u16,
}
impl Default for Prefs {
    fn default() -> Self {
        Self {
            palette_updated: true,
            quick_menu: vec![],
            context_menu: crate::center::DEFAULT_MENU.to_vec(),
            hands: Default::default(),
            shortcuts: Default::default(),
            lookup: Default::default(),
            style: Style::Lumen,
            base_rgb: None,
            accent_rgb: None,
            base: 0,
            accent: DEFAULT_ACCENT,
            dark: true,
            system: false,
            density: 1,
            font: 0,
            contrast: false,
            solid: false,
            reduced: false,
            snow: 2,
            paused: false,
            banks: 2,
            glass: 100,
            wallpaper: None,
            engines: vec![],
            icons: HashMap::new(),
            engine: 0,
            aliases: navigation::builtins(),
            categories: navigation::defaults(),
            layouts: Layout::presets(),
            layout: 0,
            tray: false,
            idle_exit_secs: 60,
            continue_downloads_on_lock: false,
            quick_new: false,
            start: None,
            restore: true,
            background: false,
            close_last: false,
            double_close: true,
            previous_click: false,
            pressure_sleep: false,
            idle_minutes: 0,
            archive_hours: 0,
            desktop_key: false,
            filter: vec![],
            exceptions: vec![],
            site_zoom: HashMap::new(),
            recent_tools: vec![],
            sites: vec![],
            local_stats: false,
            note_font: 0,
            code_font: 0,
            reader_tint: 0,
            reader_font: 0,
            reader_size: 18,
            line_height: 175,
            reader_width: 740,
        }
    }
}
impl Prefs {
    pub fn upgrade_palette(&mut self) {
        if self.palette_updated {
            return;
        }
        self.palette_updated = true;
        if self.base == 0
            && self.accent == 6
            && self.dark
            && !self.system
            && self.base_rgb.is_none()
            && self.accent_rgb.is_none()
        {
            self.accent = DEFAULT_ACCENT;
        }
    }

    pub fn engines(&self) -> impl Iterator<Item = (&str, &str)> {
        ENGINES.into_iter().chain(
            self.engines
                .iter()
                .map(|e| (e.name.as_str(), e.url.as_str())),
        )
    }
    pub fn catalog_valid(&self) -> bool {
        let unique = |names: Vec<String>| names.len() == names.iter().collect::<HashSet<_>>().len();
        self.engines.len() <= 96
            && self.engine < ENGINES.len() + self.engines.len()
            && self.aliases.len() <= 480
            && self
                .engines
                .iter()
                .all(|v| navigation::valid_entry(v, true))
            && self
                .aliases
                .iter()
                .all(|v| navigation::valid_entry(v, false))
            && unique(
                self.engines()
                    .map(|(label, _)| label.to_ascii_lowercase())
                    .collect(),
            )
            && unique(
                self.aliases
                    .iter()
                    .map(|v| v.name.to_ascii_lowercase())
                    .collect(),
            )
            && self.icons.len() <= 50000
            && self.icons.iter().all(|(s, v)| {
                v.len() <= 48
                    && !v.chars().any(char::is_control)
                    && navigation::checked_web(s).is_ok()
            })
            && self
                .lookup
                .endpoint
                .as_ref()
                .is_none_or(|v| crate::search::valid_endpoint(v))
    }
    pub fn layout(&self) -> &Layout {
        &self.layouts[self.layout]
    }
    pub fn current_mut(&mut self) -> &mut Layout {
        &mut self.layouts[self.layout]
    }
    pub fn valid(&self) -> bool {
        crate::center::valid_menu(&self.context_menu)
            && self.quick_menu.len() <= 20
            && self.quick_menu.iter().all(crate::center::Favorite::valid)
            && crate::theme::Look::global(self).valid()
            && self.layouts.len() <= 64
            && self.shortcuts.valid()
            && self.catalog_valid()
            && self.font < FONTS.len()
            && self.reader_font < FONTS.len()
            && self.note_font < FONTS.len()
            && self.code_font < CODE_FONTS.len()
            && self.reader_tint <= 3
            && (12..=36).contains(&self.reader_size)
            && (130..=250).contains(&self.line_height)
            && (300..=1280).contains(&self.reader_width)
            && self.density < 3
            && self.base < BASES.len()
            && self.accent < ACCENTS.len()
            && self.snow <= 3
            && self.banks <= 2
            && self.layout < self.layouts.len()
            && self.layouts.iter().all(Layout::valid)
            && !(self.double_close && self.previous_click)
            && self.start.as_deref().is_none_or(|url| {
                navigation::checked_web(url).is_ok() && crate::model::persistable_url(url)
            })
            && self.categories.len() <= 100
            && self.categories.iter().all(|g| {
                g.links.len() <= 500
                    && g.links
                        .iter()
                        .all(|l| navigation::checked_web(&l.url).is_ok())
            })
    }
}
/// Apply a single layout edit against a versioned copy. Distinct fields merge;
/// a conflicting edit preserves the current layout and reports its field name.
#[cfg(test)]
fn merge_layout(start: &Layout, draft: &Layout, current: &Layout) -> Result<Layout, String> {
    let json = |v: &Layout| serde_json::to_value(v).expect("layout");
    let base = json(start);
    let edits = json(draft);
    let mut next = json(current);
    for (k, v) in edits.as_object().expect("layout object") {
        if base[k] == *v {
            continue;
        }
        if next[k] != base[k] && next[k] != *v {
            return Err(format!("另一窗口也修改了 {k}，草稿已保留"));
        }
        next[k] = v.clone()
    }
    let merged: Layout = serde_json::from_value(next).map_err(|_| "布局格式无法识别")?;
    if !merged.valid() {
        return Err("布局尺寸或工具顺序无效".into());
    }
    Ok(merged)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn correct_the_legacy_palette_once_and_keep_custom_colours() {
        let defaults = Prefs::default();
        assert_eq!(defaults.accent, DEFAULT_ACCENT);
        let mut old = serde_json::to_value(defaults).unwrap();
        old.as_object_mut().unwrap().remove("palette_updated");
        old["accent"] = 6.into();
        let mut prefs: Prefs = serde_json::from_value(old).unwrap();
        assert!(!prefs.palette_updated);
        for mut custom in [
            Prefs {
                accent_rgb: Some(0xaabbcc),
                ..prefs.clone()
            },
            Prefs {
                base_rgb: Some(0x112233),
                ..prefs.clone()
            },
            Prefs {
                base: 1,
                ..prefs.clone()
            },
            Prefs {
                dark: false,
                ..prefs.clone()
            },
            Prefs {
                system: true,
                ..prefs.clone()
            },
            Prefs {
                accent: 3,
                ..prefs.clone()
            },
        ] {
            let mut expected = custom.clone();
            expected.palette_updated = true;
            custom.upgrade_palette();
            assert_eq!(custom, expected);
        }
        prefs.upgrade_palette();
        assert_eq!(prefs.accent, DEFAULT_ACCENT);
        prefs.accent = 6;
        let mut restored: Prefs =
            serde_json::from_str(&serde_json::to_string(&prefs).unwrap()).unwrap();
        restored.upgrade_palette();
        assert_eq!(restored.accent, 6);
    }

    #[test]
    fn merge() {
        let p = Prefs::default();
        assert!(p.valid());
        let l = p.layout();
        let mut draft = l.clone();
        draft.bar = false;
        let mut current = l.clone();
        current.tabs = 200;
        let merged = merge_layout(l, &draft, &current).unwrap();
        assert!(!merged.bar && merged.tabs == 200);
        draft.tabs = 180;
        assert!(merge_layout(l, &draft, &current).is_err());
    }
}
