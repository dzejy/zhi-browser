use super::super::local_storage;
use super::{
    Error, Files, ImportPlan, Result, Value, checked, flag, hidden, integer, list, safe_link,
    string,
};
use crate::model::internal_route;
use serde::Serialize;
use serde_json::{Map, json};
use std::collections::{HashMap, HashSet};
mod services;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct LegacyLink {
    pub name: String,
    pub url: String,
    pub icon: String,
}
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct LegacyGroup {
    pub name: String,
    pub links: Vec<LegacyLink>,
}
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct LegacyWorkspace {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub color: String,
}
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct LegacyTab {
    pub id: String,
    pub workspace: String,
    pub title: String,
    pub url: String,
    pub pinned: bool,
    pub scroll_y: i64,
}
/// Preview metadata only. All commands start disabled; executable payloads are omitted.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct LegacyCommand {
    pub name: String,
    pub kind: String,
    pub target: String,
}
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct LegacyLayout {
    pub previous_style: String,
    pub theme: String,
    pub snow_mode: String,
    pub snow_paused: bool,
    pub navigation: Vec<LegacyGroup>,
    pub engines: Vec<LegacyLink>,
    pub selected_engine: String,
    /// 4.0 stores the address bar separately from the home page. An inactive
    /// custom provider may still exist when defaultEngine names a built-in.
    pub address_custom: Option<LegacyLink>,
    pub workspaces: Vec<LegacyWorkspace>,
    pub active_workspace: String,
    pub tabs: Vec<LegacyTab>,
    pub active_tab: Option<usize>,
    pub commands: Vec<LegacyCommand>,
    pub panels: Vec<LegacyLink>,
    pub aliases: Vec<LegacyLink>,
    pub settings: Value,
    pub layout: Value,
    pub other_layouts: Vec<Value>,
    pub shortcuts: Vec<Value>,
    pub rules: Vec<Value>,
    pub extension_ids: Vec<String>,
    pub script_ids: Vec<String>,
    pub download_sites: Vec<String>,
    pub has_sealed_profiles: bool,
    /// One-way references in 4.0 index order. Not an identity or a grant.
    pub account_refs: Option<Vec<String>>,
    pub has_sealed_passwords: bool,
    pub needs_authorization: bool,
}

fn short(v: &Value, key: &str) -> String {
    let value = string(v, key);
    if value.len() > 2048 || value.chars().any(char::is_control) {
        String::new()
    } else {
        value
    }
}
fn token(v: &Value, key: &str) -> String {
    let value = short(v, key);
    if value.len() > 256 || value.contains([':', '\\', '/', '?', '@', '"', '<', '>']) {
        String::new()
    } else {
        value
    }
}
fn exact(url: &str) -> bool {
    safe_link(url).is_ok_and(|v| v == url)
}
fn internal_shortcut(raw: &str) -> Option<String> {
    let url = raw.strip_suffix('/').unwrap_or(raw).to_ascii_lowercase();
    (internal_route(&url) || url == "zhi://all").then_some(url)
}
/// Local text only. Avoid importing paths, data URIs or fetching favicons
/// while previewing a profile from another device.
fn preview_icon(p: &mut ImportPlan, v: &Value) -> String {
    let Some(raw) = v["icon"].as_str().filter(|s| !s.is_empty()) else {
        return String::new();
    };
    let marker = raw.strip_prefix("Icon:");
    if raw.len() > 48
        || raw.trim() != raw
        || raw.chars().any(|c| {
            c.is_control()
                || matches!(c,
            '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200b}' | '\u{feff}')
        })
        || marker.map_or_else(
            || raw.contains([':', '\\', '/', '?', '@', '"', '<', '>']),
            |name| {
                name.is_empty()
                    || !name
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
            },
        )
    {
        p.warn("图标含网址、路径或不是可用的短文字，改用本地图标");
        return String::new();
    }
    raw.to_owned()
}
fn preview_link(p: &mut ImportPlan, v: &Value, label: &str, target: &str) -> Option<LegacyLink> {
    let name = short(v, label);
    let mut url = string(v, target);
    if target == "template"
        && let Some(internal) = internal_shortcut(&url)
    {
        url = internal;
    } else if !exact(&url) {
        url.clear();
    }
    if hidden(v) || name.trim().is_empty() || url.is_empty() {
        p.skip("导航、侧栏或搜索链接不可安全迁移");
        return None;
    }
    let icon = preview_icon(p, v);
    Some(LegacyLink { name, url, icon })
}
fn preview_links(p: &mut ImportPlan, v: &Value) -> Vec<LegacyLink> {
    list(v)
        .iter()
        .filter_map(|item| preview_link(p, item, "name", "url"))
        .collect()
}
fn name_list(v: &Value) -> Vec<String> {
    list(v)
        .iter()
        .filter_map(|s| {
            s.as_str()
                .filter(|s| {
                    !s.is_empty()
                        && s.len() <= 128
                        && s.chars()
                            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'))
                })
                .map(ToOwned::to_owned)
        })
        .collect()
}
fn select(v: &Value, keys: &[&str]) -> Value {
    let mut result = Map::new();
    if hidden(v) {
        return Value::Object(result);
    }
    for &key in keys {
        match v.get(key) {
            Some(item) if item.is_number() || item.is_boolean() => {
                result.insert(key.into(), item.clone());
            }
            Some(item) if item.is_string() => {
                result.insert(key.into(), Value::String(token(v, key)));
            }
            Some(item) if item.is_array() => {
                result.insert(key.into(), json!(name_list(item)));
            }
            _ => {}
        }
    }
    Value::Object(result)
}
fn hibernation(p: &mut ImportPlan, files: &Files, prefs: &Value) -> Value {
    // Mirrors settings.ts. An older file can override only until the migration
    // marker is written. No address from a whitelist becomes an active policy.
    let legacy = if !flag(prefs, "_legacyHibernationMigrated") {
        checked(files, "hibernation.json", p)
    } else {
        Value::Null
    };
    let settings = if legacy.is_object() {
        &legacy
    } else {
        &prefs["hibernation"]
    };
    if !settings.is_object() || hidden(settings) {
        return Value::Null;
    }
    let mut summary = select(settings, &["enabled", "timeoutMinutes"]);
    summary["exceptions"] = json!(
        list(&settings["whitelist"])
            .iter()
            .filter(|v| v.is_string())
            .count()
    );
    summary["fromLegacyFile"] = json!(legacy.is_object());
    summary
}

// 4.0 serializes Chrome triples as rgb(r, g, b). Accept only complete
// integer triples or a six-digit hex color. No CSS expressions or assets.
fn theme_rgb(v: &Value) -> Option<u32> {
    let raw = v.as_str()?;
    if let Some(hex) = raw.strip_prefix('#') {
        return (hex.len() == 6 && hex.bytes().all(|c| c.is_ascii_hexdigit()))
            .then(|| u32::from_str_radix(hex, 16).ok())
            .flatten();
    }
    if raw.len() > 32 || raw.chars().any(char::is_control) {
        return None;
    }
    let mut channels = raw.strip_prefix("rgb(")?.strip_suffix(')')?.split(',');
    let mut result = 0u32;
    for _ in 0..3 {
        let channel = channels.next()?.trim_matches(' ');
        if channel.len() > 3 || !channel.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        result = (result << 8) | u32::from(channel.parse::<u8>().ok()?);
    }
    channels.next().is_none().then_some(result)
}

fn themes(p: &mut ImportPlan, files: &Files) -> Value {
    // _active.json is an optional, potentially stale cache. Never resolve
    // images or theme installation paths supplied by a registry entry.
    let registry = checked(files, "themes/_registry.json", p);
    if registry.is_null() {
        return Value::Null;
    }
    if hidden(&registry) || !registry["themes"].is_array() {
        p.skip("旧主题注册表格式不支持，原件保留");
        return Value::Null;
    }
    let entries = list(&registry["themes"]);
    let active = token(&registry, "activeThemeId");
    let mut matching = entries
        .iter()
        .filter(|v| !active.is_empty() && token(v, "id") == active);
    let mut base = None;
    let mut accent = None;
    let current = if active == "lumen-native" {
        "Lumen 原生".to_owned()
    } else if let Some(theme) = matching.next()
        && matching.next().is_none()
        && !hidden(theme)
        && !hidden(&theme["colors"])
    {
        let name = token(theme, "name");
        if !name.is_empty() {
            let palette = &theme["colors"];
            base = theme_rgb(&palette["frame"]).or_else(|| theme_rgb(&palette["toolbar"]));
            accent = theme_rgb(&palette["ntpLink"]);
            if base.is_none() && accent.is_none() {
                p.warn("附加主题没有可映射的纯色。原版图片和主题资源留在 4.0");
            }
        }
        name
    } else {
        String::new()
    };
    if current.is_empty() {
        p.warn("旧主题选择与注册表不一致，保留当前配色");
    }
    json!({"count":entries.len(), "current":current, "base_rgb":base, "accent_rgb":accent})
}

fn preferences(p: &mut ImportPlan, files: &Files, layout: &mut LegacyLayout) -> Result<()> {
    let name = if files.contains_key("browser-data/preferences.json") {
        "browser-data/preferences.json"
    } else {
        "browser-data/settings.json"
    };
    let prefs = checked(files, name, p);
    if prefs.is_null() {
        layout.settings["hibernation"] = hibernation(p, files, &prefs);
        return Ok(());
    }
    if integer(&prefs, "_schemaVersion") > 2 {
        return Err(Error::Future);
    }
    if !prefs.is_object() || hidden(&prefs) {
        p.skip("偏好配置格式无法识别，保留原件");
        return Ok(());
    }
    let blank = Value::Null;
    let personal = if hidden(&prefs["personal"]) {
        p.skip("个人偏好标为私有或临时，未读取其中设置");
        &blank
    } else {
        &prefs["personal"]
    };
    let fields = &[
        "name",
        "home",
        "wallpaper",
        "quickSearch",
        "pins",
        "hidden",
        "order",
        "titleOrder",
        "titleHidden",
        "addressSide",
        "addressWidth",
        "addressActions",
        "addressBookmark",
        "addressCopy",
        "addressPaste",
        "toolLimit",
        "hideEmptyBookmarks",
        "tabWidth",
        "tabShape",
        "tabHeight",
        "bookmarkSize",
        "bookmarkGap",
        "bookmarkLabels",
        "sidebarSide",
        "panelWidth",
        "panelSide",
        "aiWidth",
        "aiSide",
        "aiDock",
        "showClock",
        "showLinks",
        "showSearch",
    ];
    layout.layout = select(&personal["layout"], fields);
    layout.other_layouts = list(&personal["layouts"])
        .iter()
        .filter(|item| !hidden(item) && item.is_object())
        .map(|v| select(v, fields))
        .collect();
    let pins = name_list(&layout.layout["pins"]);
    let hidden_tools = name_list(&layout.layout["hidden"]);
    if hidden_tools.iter().any(|h| pins.contains(h)) {
        p.warn("固定与隐藏项目冲突，建议保留个人固定选择。原布局可预览")
    }
    if layout.layout["wallpaper"]
        .as_str()
        .is_some_and(|s| s == "custom")
    {
        p.warn("自定义壁纸保留在 4.0 站点存储。请单独选择受信图片，默认雪山仍可用")
    }
    if layout.layout.get("panelSide").is_some() || layout.layout.get("aiSide").is_some() {
        p.warn("旧版面板侧边仅供预览，5.0 的临时面板从触发处展开")
    }
    layout.settings = select(
        &prefs,
        &[
            "showBookmarkBar",
            "themeColor",
            "uiFont",
            "webDarkMode",
            "displayLanguage",
        ],
    );
    layout.settings["appearance"] = select(
        &prefs["appearance"],
        &["themeMode", "density", "accentColor"],
    );
    layout.settings["hibernation"] = hibernation(p, files, &prefs);
    layout.settings["workspace"] = select(
        &prefs["workspace"],
        &[
            "tabLayout",
            "sidebarWidth",
            "sidebarCollapsed",
            "autoCollapse",
        ],
    );
    layout.settings["tabs"] = select(
        &prefs["tabs"],
        &["newTabPosition", "newTabFocus", "closeTabActivate"],
    );
    let search = &prefs["search"];
    if !hidden(search) {
        if let Some(id) = search["defaultEngine"].as_str() {
            if matches!(id, "google" | "bing" | "baidu" | "duckduckgo" | "custom") {
                layout.settings["search"] = json!({"defaultEngine": id});
            } else {
                p.warn("旧地址栏的默认搜索引擎无法识别，保留当前选择")
            }
        }
        let custom = &search["customEngine"];
        if !custom.is_null()
            && let Some(link) = preview_link(p, custom, "name", "urlTemplate")
        {
            if single_provider(&link.url) {
                layout.address_custom = Some(link);
            } else {
                p.skip("旧地址栏自定义搜索模板无效，保留原件");
            }
        }
        if search["defaultEngine"] == "custom" && layout.address_custom.is_none() {
            p.warn("旧地址栏默认的自定义搜索引擎不可用，保留当前选择")
        }
    }
    layout.settings["toolbar"] = select(
        &prefs["toolbar"],
        &[
            "backButton",
            "forwardButton",
            "reloadStopButton",
            "proxyButton",
            "homeButton",
            "adBlockButton",
            "darkModeButton",
            "translateButton",
            "readerButton",
            "bookmarkButton",
            "bookmarksButton",
            "historyButton",
            "downloadsButton",
            "snifferButton",
            "scriptsButton",
            "webPanelButton",
            "splitViewButton",
            "aiButton",
            "settingsButton",
        ],
    );
    layout.settings["personal"] = select(
        personal,
        &[
            "menu",
            "favorites",
            "bandwidth",
            "retries",
            "organize",
            "rememberPaths",
            "doubleClose",
            "rightClose",
            "wheel",
            "superDrag",
        ],
    );
    layout.settings["personal"]["gestures"] = select(
        &personal["gestures"],
        &[
            "U", "D", "L", "R", "UD", "DU", "LR", "RL", "UL", "RU", "DR", "DL", "LD", "LU", "RD",
            "UR", "X1", "X2", "blank",
        ],
    );
    services::settings(&prefs, layout);
    layout.settings["downloader"] = select(
        &prefs["downloader"],
        &[
            "defaultThreads",
            "maxConcurrent",
            "type",
            "externalDownloaderType",
        ],
    );
    layout.aliases = list(&personal["aliases"])
        .iter()
        .filter_map(|v| preview_link(p, v, "word", "template"))
        .collect();
    Ok(())
}

fn single_provider(raw: &str) -> bool {
    raw.len() <= 4096
        && raw.matches("%s").count() == 1
        && !raw.chars().any(char::is_whitespace)
        && raw
            .split_once('#')
            .is_none_or(|(_, fragment)| !fragment.contains("%s"))
        && raw.split_once("://").is_some_and(|(_, rest)| {
            !rest
                .split(['/', '?', '#'])
                .next()
                .unwrap_or_default()
                .contains("%s")
        })
        && exact(&raw.replace("%s", "preview"))
}
fn home_default(name: &str) -> Option<LegacyLink> {
    // 4.0 newtab/defaultEngines.ts is used when no stored list exists.
    let url = match name {
        "百度" => "https://www.baidu.com/s?wd=",
        "秘塔AI" => "https://metaso.cn/?q=",
        "Google" => "https://www.google.com/search?q=",
        "必应" => "https://www.bing.com/search?q=",
        "Duck" => "https://duckduckgo.com/?q=",
        "B站" => "https://search.bilibili.com/all?keyword=",
        "知乎" => "https://www.zhihu.com/search?type=content&q=",
        "百度AI" => "https://chat.baidu.com/search?word=",
        _ => return None,
    };
    Some(LegacyLink {
        name: name.into(),
        url: url.into(),
        icon: String::new(),
    })
}

fn home(p: &mut ImportPlan, files: &Files, layout: &mut LegacyLayout) {
    let v = match local_storage::read(files) {
        Ok(value) if !value.is_null() => {
            if files.contains_key("zhi-home-export.json") {
                p.warn("检测到两份首页数据。优先预览旧版最后一次提交的设置")
            }
            value
        }
        Ok(_) => checked(files, "zhi-home-export.json", p),
        Err(_) => {
            p.skip("旧版首页存储损坏或版本不支持，已保留原件");
            Value::Null
        }
    };
    if hidden(&v) {
        p.skip("不迁移私密首页配置");
        return;
    }
    layout.previous_style = token(&v, "zhi.ui.visualMode");
    if !layout.previous_style.is_empty() {
        p.warn("旧风格的手选来源不明，保留预览。首次打开为炫")
    }
    layout.theme = token(&v, "zhi.theme.current");
    layout.snow_mode = token(&v, "zhi-snow-mode");
    layout.snow_paused = string(&v, "zhi-snow-paused") == "true" || flag(&v, "zhi-snow-paused");
    layout.selected_engine = short(&v, "zhi-nav-selected-engine");
    for item in list(&v["zhi-nav-links"]) {
        let name = short(item, "name");
        if hidden(item) || name.trim().is_empty() || !item["links"].is_array() {
            p.skip("首页分类无效");
            continue;
        }
        layout.navigation.push(LegacyGroup {
            name,
            links: preview_links(p, &item["links"]),
        });
    }
    layout.engines = preview_links(p, &v["zhi-nav-engines"]);
    if (v["zhi-nav-engines"].is_null()
        || v["zhi-nav-engines"].as_array().is_some_and(Vec::is_empty))
        && let Some(known) = home_default(&layout.selected_engine)
    {
        layout.engines.push(known)
    }
    if !layout.selected_engine.is_empty()
        && !layout
            .engines
            .iter()
            .any(|e| e.name == layout.selected_engine)
    {
        p.warn("旧版选中的搜索引擎已缺失，请核对后应用")
    }
    if !hidden(&v["zhi-commands"]) {
        for command in list(&v["zhi-commands"]["custom"]) {
            add_command(p, layout, command, "name", "target")
        }
    }
}

fn session(p: &mut ImportPlan, files: &Files, layout: &mut LegacyLayout) -> Result<()> {
    let spaces = checked(files, "workspaces.json", p);
    let session = checked(files, "browser-data/session.json", p);
    if integer(&session, "version") > 4 {
        return Err(Error::Future);
    }
    if hidden(&session) || hidden(&spaces) {
        p.skip("会话或工作区清单标为临时、私有或排除，保留原件");
        return Ok(());
    }
    if session
        .get("version")
        .is_some_and(|v| !matches!(v.as_i64(), Some(3 | 4)))
    {
        p.skip("会话版本无法和 4.0 核对，保留原件");
        return Ok(());
    }
    let mut workspaces = HashSet::new();
    let mut tabs = HashMap::new();
    let mut pins = HashSet::new();
    let mut blocked_tabs = HashSet::new();
    let mut blocked_spaces = HashSet::new();
    for w in list(&spaces["workspaces"]) {
        let id = token(w, "id");
        if hidden(w) || id.is_empty() || !workspaces.insert(id.clone()) {
            blocked_tabs.extend(name_list(&w["tabIds"]));
            blocked_tabs.extend(name_list(&w["pinnedTabIds"]));
            if !id.is_empty() {
                blocked_spaces.insert(id);
            }
            p.skip("工作区编号重复、缺失或属于私有资料");
            continue;
        }
        for tab in name_list(&w["tabIds"])
            .into_iter()
            .chain(name_list(&w["pinnedTabIds"]))
        {
            if tabs
                .insert(tab.clone(), id.clone())
                .is_some_and(|prior| prior != id)
            {
                blocked_tabs.insert(tab);
            }
        }
        pins.extend(name_list(&w["pinnedTabIds"]));
        layout.workspaces.push(LegacyWorkspace {
            id,
            name: short(w, "name"),
            icon: token(w, "icon"),
            color: token(w, "color"),
        });
    }
    layout
        .workspaces
        .retain(|w| !blocked_spaces.contains(&w.id));
    workspaces.retain(|id| !blocked_spaces.contains(id));
    if layout.workspaces.is_empty() && !list(&spaces["workspaces"]).is_empty() {
        p.skip("无法核对原工作区归属，会话未迁移");
        return Ok(());
    }
    let implicit = layout.workspaces.is_empty();
    if implicit {
        layout.workspaces.push(LegacyWorkspace {
            id: "default".into(),
            name: "默认工作区".into(),
            ..Default::default()
        });
        workspaces.insert("default".into());
    }
    layout.active_workspace = [
        token(&session, "activeWorkspaceId"),
        token(&spaces, "activeWorkspaceId"),
    ]
    .into_iter()
    .find(|id| workspaces.contains(id))
    .unwrap_or_else(|| layout.workspaces[0].id.clone());
    if let Some(value) = spaces
        .get("tabLayout")
        .and_then(Value::as_str)
        .filter(|v| matches!(*v, "horizontal" | "vertical"))
    {
        layout.settings["workspace"]["tabLayout"] = Value::String(value.into())
    }
    let mut used = HashSet::new();
    for (i, tab) in list(&session["tabs"]).iter().enumerate() {
        let url = string(tab, "url");
        if hidden(tab) || (!internal_route(&url) && !exact(&url)) {
            p.skip(format!(
                "会话第 {} 项为临时、私有或不可安全重开的网址",
                i + 1
            ));
            continue;
        }
        let mut id = token(tab, "id");
        if id.is_empty() {
            id = format!("legacy-{i}")
        }
        if !used.insert(id.clone()) || blocked_tabs.contains(&id) {
            p.skip(format!("会话第 {} 项编号重复、私有或归属不明", i + 1));
            continue;
        }
        let mut workspace = token(tab, "workspaceId");
        if (tab.get("workspaceId").is_some() && workspace.is_empty())
            || (!workspace.is_empty() && tabs.get(&id).is_some_and(|owner| owner != &workspace))
            || (workspace.is_empty() && !tabs.contains_key(&id) && !blocked_spaces.is_empty())
        {
            p.skip(format!("会话第 {} 项工作区关联冲突，未自动分配", i + 1));
            continue;
        }
        if workspace.is_empty() {
            workspace = tabs.get(&id).unwrap_or(&layout.active_workspace).clone();
        }
        if !workspaces.contains(&workspace) {
            p.skip(format!(
                "会话第 {} 项找不到原工作区，未转移至其他身份",
                i + 1
            ));
            continue;
        }
        if session["activeIndex"].as_u64() == Some(i as u64) {
            layout.active_tab = Some(layout.tabs.len())
        }
        let pinned = flag(tab, "isPinned") || pins.contains(&id);
        layout.tabs.push(LegacyTab {
            id,
            workspace,
            title: short(tab, "title"),
            url,
            pinned,
            scroll_y: integer(tab, "scrollY").max(0),
        });
    }
    if implicit && layout.tabs.is_empty() {
        // A preferences-only export must not offer an invented workspace.
        layout.workspaces.clear();
        layout.active_workspace.clear();
    }
    Ok(())
}

fn add_command(p: &mut ImportPlan, layout: &mut LegacyLayout, v: &Value, label: &str, field: &str) {
    let name = short(v, label);
    if name.trim().is_empty() || hidden(v) {
        p.skip("旧命令缺少名称或不允许迁移");
        return;
    }
    let kind = token(v, "type");
    let mut target = string(v, field);
    if matches!(kind.as_str(), "quick" | "open-url")
        && let Some(url) = internal_shortcut(&target)
    {
        target = url;
    } else if !matches!(kind.as_str(), "open-url" | "quick" | "search") || !exact(&target) {
        target.clear();
        p.warn("脚本、外部程序或敏感命令只展示名称，需重新授权")
    }
    layout.commands.push(LegacyCommand { name, kind, target })
}
fn shortcuts(p: &mut ImportPlan, files: &Files, layout: &mut LegacyLayout) {
    let data = checked(files, "shortcuts.json", p);
    if data.is_null() {
        return;
    }
    if !data["shortcuts"].is_array() || hidden(&data) {
        p.skip("旧快捷键配置格式未知或属于私有资料，保留原件");
        return;
    }
    // Do not run command IDs through the URL/path guard: the original action
    // namespace uses colons, and '/' and '\' are valid physical key names.
    // Keep duplicate rows in source order for the app's conflict report.
    for (index, v) in list(&data["shortcuts"]).iter().enumerate() {
        if index >= 512 {
            p.warn("旧快捷键列表超过 512 项，超出部分只保留在原件中");
            break;
        }
        let Some(id) = v["id"].as_str().filter(|s| {
            !s.is_empty()
                && s.len() <= 96
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b':' | b'-' | b'_'))
        }) else {
            p.skip(format!("快捷键第 {} 项缺少可识别的动作编号", index + 1));
            continue;
        };
        let Some(key) = v["currentKey"].as_str().filter(|s| {
            s.len() <= 96
                && !s.contains("://")
                && !s.contains(":\\")
                && !s.chars().any(|c| {
                    c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                })
        }) else {
            p.skip(format!(
                "快捷键第 {} 项缺少可核对的组合，保留原件",
                index + 1
            ));
            continue;
        };
        if hidden(v) || v.get("enabled").is_some_and(|e| !e.is_boolean()) {
            p.skip(format!("快捷键第 {} 项被排除或启用状态未知", index + 1));
            continue;
        }
        layout.shortcuts.push(json!({
            "id":id,"currentKey":key,"enabled":v["enabled"].as_bool().unwrap_or(true)
        }));
    }
}
fn addons(p: &mut ImportPlan, files: &Files, layout: &mut LegacyLayout) {
    for v in list(&checked(files, "custom-commands.json", p)) {
        add_command(p, layout, v, "label", "payload")
    }
    shortcuts(p, files, layout);
    let panels = checked(files, "web-panels.json", p);
    if !hidden(&panels) {
        layout.panels = preview_links(p, &panels["panels"]);
    }
    services::rules(p, files, layout);
    for v in list(&checked(files, "extension-registry.json", p)) {
        let id = token(v, "id");
        if !id.is_empty() && !hidden(v) {
            layout.extension_ids.push(id)
        }
    }
    let scripts = checked(files, "userscripts/scripts.json", p);
    if !hidden(&scripts)
        && let Some(scripts) = scripts.as_object()
    {
        for (k, v) in scripts {
            if k.len() <= 128
                && !hidden(v)
                && k.chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
            {
                layout.script_ids.push(k.to_owned())
            }
        }
    }
    if !layout.script_ids.is_empty() || !layout.extension_ids.is_empty() || !layout.rules.is_empty()
    {
        p.warn("扩展、脚本仅供盘点。兼容规则需要单独核对，导入后停用")
    }
}

pub(super) fn preview(p: &mut ImportPlan, files: &Files) -> Result<LegacyLayout> {
    let mut out = LegacyLayout {
        settings: Value::Object(Map::new()),
        ..Default::default()
    };
    preferences(p, files, &mut out)?;
    out.settings["themes"] = themes(p, files);
    home(p, files, &mut out);
    session(p, files, &mut out)?;
    addons(p, files, &mut out);
    // Only detect the password vault. Never open it.
    let vault = p.source.join("browser-data/passwords.json");
    out.has_sealed_passwords = crate::local_path::check(&vault).is_ok()
        && vault.symlink_metadata().is_ok_and(|md| md.is_file());
    out.needs_authorization |= out.has_sealed_passwords;
    let sites = checked(files, "browser-data/download-sites.json", p);
    if !sites.is_null() && !sites.is_array() {
        p.warn("旧版站点下载目录清单结构未知，未使用其中路径");
    }
    for row in list(&sites).iter().take(250) {
        if let [Value::String(host), Value::String(_)] = list(row)
            && let Ok(host) = crate::history_host(host)
            && !host.is_empty()
            && !out.download_sites.contains(&host)
        {
            out.download_sites.push(host);
        }
    }
    if !out.download_sites.is_empty() {
        p.warn("仅盘点设有下载目录的站点。旧路径没有打开或应用，请重新选择");
    }
    p.warn("登录、密码、代理订阅与 API 凭据不进入预览，需重新授权");
    Ok(out)
}
