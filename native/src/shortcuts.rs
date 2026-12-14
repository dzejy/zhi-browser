//! One registry for keyboard routing, menus, the launcher and CEF. Global
//! registration is independent and always opt in. An absent override falls
//! back to the default, an explicit empty override leaves the key disabled.
use crate::{
    geometry::Rect,
    model::*,
    panel::{Panel, Tone},
    prefs::Tool,
    runtime::{Core, Notice},
    shell::{Cx, Shell},
    spaces::{GroupOp, Op, TabSection, Way},
    ui::*,
};
use gpui::{self as g, Window};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
mod catalog;
pub use catalog::CATALOG;
mod system;
pub use system::{Hotkeys, Origin, Signal};
mod dispatch;
mod panel;

#[derive(Default, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Bindings {
    custom: BTreeMap<String, String>,
    global: BTreeSet<String>,
    migrated: BTreeSet<String>,
    conflicts: Vec<Conflict>,
    pub selection: bool,
    pub floating_new: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Conflict {
    action: String,
    old: String,
    reason: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyAction {
    Edit(usize),
    Save(usize),
    Disable(usize),
    Default(usize),
    ToggleSystem(usize),
    RestoreGlobal,
    SelectText,
    Floating,
    Recheck,
    Stop,
    Reload(bool),
    Fire(usize),
    ShowSearch,
}
fn act(op: KeyAction) -> Intent {
    Intent::Binding(op)
}
pub fn chord(k: &str, ctrl: bool, alt: bool, shift: bool) -> String {
    let k = match k {
        "+" => "=",
        "?" => "/",
        "<" => ",",
        ">" => ".",
        "_" => "-",
        "return" => "enter",
        "esc" => "escape",
        "apps" => "contextmenu",
        _ => k,
    };
    format!(
        "{}{}{}{}",
        if ctrl { "ctrl+" } else { "" },
        if alt { "alt+" } else { "" },
        if shift { "shift+" } else { "" },
        k.to_ascii_lowercase()
    )
}
pub fn human(k: &str) -> String {
    if k.is_empty() {
        return "未绑定".into();
    }
    k.split('+')
        .map(|s| match s {
            "ctrl" => "Ctrl".into(),
            "shift" => "Shift".into(),
            "alt" => "Alt".into(),
            "left" => "←".into(),
            "right" => "→".into(),
            "down" => "↓".into(),
            "up" => "↑".into(),
            "pageup" => "PageUp".into(),
            "pagedown" => "PageDown".into(),
            "escape" => "Esc".into(),
            _ => {
                let mut cs = s.chars();
                cs.next().map_or(String::new(), |c| {
                    format!("{}{}", c.to_ascii_uppercase(), cs.as_str())
                })
            }
        })
        .collect::<Vec<String>>()
        .join("+")
}
fn canonical(s: &str) -> Fallible<String> {
    let mut raw = s.trim().to_ascii_lowercase().replace(' ', "");
    if raw.len() > 40 || raw.is_empty() {
        return Err("请输入组合键，例如 Ctrl+Shift+K".into());
    }
    if raw.ends_with("++") {
        raw.pop();
        raw.push('=')
    }
    let mut tokens = raw.split('+').collect::<Vec<_>>();
    let key = tokens.pop().unwrap();
    let (mut c, mut a, mut shift) = (false, false, false);
    for tok in tokens {
        match tok {
            "ctrl" | "control" | "commandorcontrol" | "cmdorctrl" if !c => c = true,
            "alt" | "option" if !a => a = true,
            "shift" if !shift => shift = true,
            _ => return Err("仅使用 Ctrl、Alt、Shift 和一个按键".into()),
        }
    }
    let key = match key {
        "←" => "left",
        "→" => "right",
        "↑" => "up",
        "↓" => "down",
        "esc" => "escape",
        "return" => "enter",
        "del" => "delete",
        "comma" => ",",
        "slash" => "/",
        v => v,
    };
    let function = key.strip_prefix('f').is_some_and(|s| {
        !s.starts_with('0') && s.parse::<u8>().is_ok_and(|v| (1..=12).contains(&v))
    });
    let ordinary = key.len() == 1
        && (key.as_bytes()[0].is_ascii_alphanumeric() || "=-,./\\;'[]\x60".contains(key))
        || matches!(
            key,
            "tab"
                | "enter"
                | "space"
                | "backspace"
                | "insert"
                | "delete"
                | "home"
                | "end"
                | "pageup"
                | "pagedown"
                | "up"
                | "down"
                | "left"
                | "right"
        );
    if !(function || (c || a) && ordinary || key == "escape" || key == "contextmenu") {
        return Err("普通字符需要 Ctrl 或 Alt，避免影响网页与中文输入".into());
    }
    let value = chord(key, c, a, shift);
    if a && matches!(key, "tab" | "space" | "f4" | "escape")
        || c && a && key == "delete"
        || c && key == "escape"
        || matches!(
            value.as_str(),
            "ctrl+a"
                | "ctrl+c"
                | "ctrl+v"
                | "ctrl+x"
                | "ctrl+z"
                | "ctrl+y"
                | "ctrl+shift+z"
                | "ctrl+insert"
                | "ctrl+backspace"
                | "ctrl+delete"
                | "ctrl+left"
                | "ctrl+right"
                | "ctrl+home"
                | "ctrl+end"
        )
    {
        return Err("该组合由系统或文字编辑使用，可改用 Ctrl+Alt+字母".into());
    }
    Ok(value)
}
fn label(id: &str) -> &'static str {
    CATALOG
        .iter()
        .find(|e| e.0 == id)
        .map_or("未知命令", |e| e.1)
}
fn global_allowed(id: &str) -> bool {
    CATALOG
        .iter()
        .any(|v| v.0 == id && (v.4 || v.0 == "browser:desktop"))
}
impl Bindings {
    pub fn lookup(&self, pressed: &str) -> Option<&'static str> {
        if pressed.is_empty() {
            return None;
        }
        CATALOG
            .iter()
            .find(|e| self.value(e.0) == pressed)
            .map(|e| e.0)
    }
    pub fn value(&self, id: &str) -> &str {
        self.custom
            .get(id)
            .map(String::as_str)
            .or_else(|| CATALOG.iter().find(|v| v.0 == id).map(|e| e.3))
            .unwrap_or("")
    }
    pub fn valid(&self) -> bool {
        let mut codes = HashSet::new();
        self.custom.len() <= CATALOG.len()
            && self.conflicts.len() <= 128
            && self
                .global
                .iter()
                .all(|v| global_allowed(v) && self.system_key(v).is_ok())
            && self.custom.iter().all(|(id, s)| {
                CATALOG.iter().any(|v| v.0 == id)
                    && (s.is_empty() || canonical(s).as_deref() == Ok(s.as_str()))
            })
            && CATALOG
                .iter()
                .map(|e| self.value(e.0))
                .filter(|s| !s.is_empty())
                .all(|s| codes.insert(s))
    }
    fn apply(&mut self, id: &str, raw: &str) -> Fallible {
        let item = CATALOG.iter().find(|v| v.0 == id).ok_or("无法识别该动作")?;
        let k = if raw.is_empty() {
            String::new()
        } else {
            canonical(raw)?
        };
        if k == "escape" && id != "nav:stop" || k == "contextmenu" && id != "tab:actions" {
            return Err("保留 Esc 以便退出，以及菜单键以便打开操作菜单".into());
        }
        if let Some(owner) = self.lookup(&k)
            && owner != id
        {
            return Err(format!(
                "{} 已用于「{}」，请使用其他组合",
                human(&k),
                label(owner)
            ));
        }
        if k == item.3 {
            self.custom.remove(id);
        } else {
            self.custom.insert(id.to_owned(), k);
        }
        if self.system_key(id).is_err() {
            self.global.remove(id);
        }
        Ok(())
    }
    fn system_key(&self, id: &str) -> Fallible<&str> {
        let key = self.value(id);
        if !global_allowed(id) || key.is_empty() || system::virtual_key(key).is_none() {
            return Err("系统入口需要 Ctrl 或 Alt 加普通字母或数字".into());
        }
        Ok(key)
    }
    pub fn import(&mut self, entries: &[Value]) -> Vec<String> {
        let mut report = vec![];
        let mut used = HashSet::new();
        let mut import = Vec::new();
        let mut skipped = vec![];
        for value in entries.iter().take(128) {
            let Some(id) = value["id"].as_str().filter(|s| {
                s.len() <= 64
                    && s.bytes()
                        .all(|v| v.is_ascii_alphanumeric() || b":-_".contains(&v))
            }) else {
                continue;
            };
            let key = value["currentKey"].as_str().unwrap_or("");
            let limited = key
                .chars()
                .filter(|c| !c.is_control())
                .take(40)
                .collect::<String>();
            let mut issue = |reason: &str| {
                skipped.push(Conflict {
                    action: id.to_string(),
                    old: limited.clone(),
                    reason: reason.to_owned(),
                })
            };
            if !used.insert(id) {
                issue("旧配置重复，以首个条目为准");
                continue;
            }
            if !CATALOG.iter().any(|e| e.0 == id) {
                issue("没有同名命令");
                continue;
            }
            let key = if !value["enabled"].as_bool().unwrap_or(true) {
                String::new()
            } else {
                match canonical(key) {
                    Ok(k) => k,
                    Err(e) => {
                        issue(&e);
                        continue;
                    }
                }
            };
            import.push((id, key));
        }
        // Stage as a group so two deliberate swaps can both be applied.
        let mut next = self.clone();
        // Preserve the source's stated priority. Alphabetical iteration
        // could silently give a restored tab binding to an unrelated action.
        for &(id, _) in &import {
            next.custom.insert(id.into(), String::new());
        }
        for (id, key) in &import {
            if let Err(reason) = next.apply(id, key) {
                skipped.push(Conflict {
                    action: id.to_string(),
                    old: key.clone(),
                    reason,
                });
                continue;
            }
            if CATALOG.iter().any(|e| e.0 == *id && e.4) && !key.is_empty() {
                next.migrated.insert(id.to_string());
            }
        }
        // Restore the unmodified bindings on rejected entries whenever free.
        for item in &skipped {
            if !next.value(&item.action).is_empty() {
                continue;
            }
            if import
                .iter()
                .any(|(id, value)| *id == item.action && !value.is_empty())
            {
                let _ = next.apply(&item.action, self.value(&item.action));
            }
        }
        let active = std::mem::take(&mut next.global);
        next.global = active
            .into_iter()
            .filter(|id| self.value(id) == next.value(id) && next.system_key(id).is_ok())
            .collect();
        let count = skipped.len();
        for issue in skipped {
            if next.conflicts.len() >= 128 {
                break;
            }
            if !next.conflicts.contains(&issue) {
                next.conflicts.push(issue)
            }
        }
        report.push(format!("读取 {} 个键位，{count} 项需在快捷键页核对。已记住 {} 个旧系统入口，当前不注册新组合。",import.len(),next.migrated.len()));
        if next.valid() {
            *self = next
        } else {
            report.push("存在未解决的冲突，快捷键保持不变".into())
        }
        report
    }
    pub fn app_keys(&self) -> Vec<String> {
        let mut list = CATALOG
            .iter()
            .map(|e| self.value(e.0))
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect::<BTreeSet<_>>();
        list.insert("contextmenu".into());
        list.insert("escape".into());
        if list.contains("ctrl+=") {
            list.insert("ctrl+shift+=".into());
        }
        if list.contains("f5") {
            list.insert("ctrl+f5".into());
        }
        for i in 1..=9 {
            list.insert(format!("ctrl+alt+{i}"));
        }
        list.insert("ctrl+shift+enter".into());
        list.into_iter().collect()
    }
    pub fn tool_key(&self, t: Tool) -> String {
        let id = match t {
            Tool::Back => "nav:back",
            Tool::Forward => "nav:forward",
            Tool::Reload => "nav:reload",
            Tool::Home => "nav:home",
            Tool::Command => "command-palette:toggle",
            Tool::Screenshot => "screenshot:capture",
            Tool::Note => "quick-note:toggle",
            Tool::Proxy => "proxy:toggle",
            Tool::Dark => "darkmode:toggle",
            Tool::Translate => "translate:page",
            Tool::Read => "reader:toggle",
            Tool::Star => "bookmark:add",
            Tool::Bookmarks => "bookmark:manage",
            Tool::History => "browser:history",
            Tool::Downloads => "browser:downloads",
            Tool::Ai => "ai:toggle",
            Tool::Settings => "browser:settings",
            Tool::Private => "tab:incognito-new",
            Tool::Find => "page:find",
            Tool::Print => "page:print",
            Tool::Dev => "devtools:toggle",
            Tool::Tabs => "tab:search",
            Tool::Split => "space:split",
            Tool::Agent => "agent:open",
            Tool::Style => "browser:style",
            Tool::Tasks => "tasks:all",
            Tool::Library => "research:library",
            Tool::Rules => "system:rules",
            Tool::Performance => "system:performance",
            Tool::Time => "session:all",
            Tool::Privacy => "browser:privacy",
            Tool::Help => "browser:help",
            Tool::Layout => "system:layout",
            Tool::Theme => "system:themes",
            Tool::Windows => "space:window",
            Tool::Sound => "tab:mute",
            Tool::Clipboard => "page:copy-plain",
            Tool::Menu => "tab:menu",
            _ => return String::new(),
        };
        let s = self.value(id);
        if s.is_empty() {
            String::new()
        } else {
            human(s)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalog_has_unique_keys_and_ids() {
        let b = Bindings::default();
        assert!(b.valid());
        let mut ids = HashSet::new();
        for &(id, _, _, key, _) in CATALOG {
            assert!(ids.insert(id));
            assert_eq!(canonical(key).unwrap(), key);
            assert_eq!(b.lookup(key), Some(id))
        }
        assert_eq!(CATALOG.iter().filter(|v| v.4).count(), 10);
        assert_eq!(CATALOG.iter().filter(|v| v.2 != "智浏览器 5.0").count(), 53);
        assert!(b.global.is_empty())
    }
    #[test]
    fn preserve_custom_bindings_without_installing_global_keys() {
        let mut b = Bindings::default();
        let rows = serde_json::json!([
            {"id":"tab:new","currentKey":"Ctrl+Shift+T","enabled":true},
            {"id":"tab:restore","currentKey":"Ctrl+T","enabled":true},
            {"id":"browser:history","currentKey":"","enabled":false},
            {"id":"command-palette:toggle","currentKey":"Alt+K","enabled":true},
            {"id":"darkmode:toggle","currentKey":"Ctrl+T","enabled":true}
        ]);
        b.import(rows.as_array().unwrap());
        assert!(b.valid() && b.global.is_empty());
        assert_eq!(b.value("tab:new"), "ctrl+shift+t");
        assert_eq!(b.value("tab:restore"), "ctrl+t");
        assert_eq!(b.value("browser:history"), "");
        assert!(b.migrated.contains("command-palette:toggle"));
        assert_eq!(b.value("command-palette:toggle"), "alt+k");
        assert_eq!(b.value("darkmode:toggle"), "alt+d");
        assert!(b.conflicts.iter().any(|v| v.action == "darkmode:toggle"));
        let before = b.clone();
        b.import(rows.as_array().unwrap());
        assert_eq!(
            b, before,
            "importing the same conflict list must be idempotent"
        );
        assert!(b.apply("nav:home", "alt+k").is_err());
    }
    #[test]
    fn preserve_text_entry_and_altgr() {
        for invalid in [
            "ctrl+alt+delete",
            "ctrl+c",
            "z",
            "alt+tab",
            "alt+f4",
            "ctrl+ctrl+f",
            "ctrl+shift+esc",
            "win+m",
        ] {
            assert!(canonical(invalid).is_err(), "{invalid}")
        }
        assert_eq!(canonical("Shift+Ctrl+/").unwrap(), "ctrl+shift+/");
        assert_eq!(canonical("Control++").unwrap(), "ctrl+=");
        assert!(system::virtual_key("ctrl+alt+k").is_some());
        assert!(system::virtual_key("ctrl+f4").is_none());
    }
}
