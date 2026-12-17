//! Only human-readable names and stable semantic identifiers are exposed to
//! assistive technology. Do not serialize Intent (may contain URL, path, note,
//! clipboard or credential data). A stale provider cannot act on another row.
use crate::{
    geometry::Rect,
    prefs::Tool,
    shell::{Cx, Shell},
    ui::*,
};
use gpui::{self as g, div, prelude::*, px};

#[derive(Debug, Clone)]
pub struct Report {
    pub bounds: Rect,
    pub label: String,
    pub role: g::Role,
    pub value: Option<f64>,
}
impl Plane {
    pub fn describe(&mut self, r: Rect, text: &str, role: g::Role) {
        if !text.trim().is_empty() && r.visible() {
            self.reports.push(Report {
                bounds: r,
                label: text.into(),
                role,
                value: None,
            })
        }
    }
    pub fn bar(&mut self, r: Rect, k: f32) {
        self.reports.push(Report {
            bounds: r,
            label: "进度".into(),
            role: g::Role::ProgressIndicator,
            value: Some(f64::from((k * 100.).clamp(0., 100.))),
        })
    }
}
impl Report {
    pub fn present(self, index: usize) -> impl IntoElement {
        let r = self.bounds;
        let mut node = div()
            .id(("message", index))
            .absolute()
            .left(px(r.x))
            .top(px(r.y))
            .w(px(r.w))
            .h(px(r.h))
            .role(self.role);
        // AccessKit derives the Windows accessible name for static labels
        // from the string value. Other roles use the explicit label.
        node = if self.role == g::Role::Label {
            node.aria_value(self.label)
        } else {
            node.aria_label(self.label)
        };
        if self.role == g::Role::Heading {
            node = node.aria_level(2)
        }
        if let Some(n) = self.value {
            node = node
                .aria_numeric_value(n)
                .aria_min_numeric_value(0.)
                .aria_max_numeric_value(100.)
        }
        node
    }
}
pub fn field_id(f: Field) -> String {
    use Field::*;
    let s = match f {
        Address => "address",
        Home => "home",
        Search => "search",
        Lens => "lookup",
        Query => "query",
        Finder => "commands",
        KeyQuery => "key-search",
        SettingsQuery => "settings-search",
        Question => "question",
        Name => "name",
        Line => "line",
        Title => "title",
        Url => "url",
        Folder => "folder",
        Memo(_) | NoteEdit(..) | Detached(..) | CompareMemo(..) => "note",
        Find => "find",
        Caption => "caption",
        Glyph => "glyph",
        Secret => "credential",
        Alias => "alias",
        Chord => "chord",
        Engine => "engine",
        Path => "path",
        Start => "start",
        Quote => "quote",
        Net(i) => return format!("zhi.field.network-{i}"),
        Site(i) => return format!("zhi.field.site-{i}"),
        Theme(i) => return format!("zhi.field.theme-{i}"),
        Transfer(i) => return format!("zhi.field.transfer-{i}"),
        Lab(i) => return format!("zhi.field.lab-{i}"),
        Provider => "provider",
        Endpoint => "endpoint",
        Model => "model",
        Lookup => "search-lookup",
        Flash => "search-flash",
        Tag => "tag",
        Subscription => "subscription",
    };
    format!("zhi.field.{s}")
}
fn ident(action: &Intent, d: u8, ordinal: usize) -> String {
    use Intent::*;
    let code = match action {
        ExtensionButton(0) => "extension-bitwarden",
        ExtensionButton(1) => "extension-muse",
        Tool(k) => return format!("zhi.tool.{k:?}.{d}.{ordinal}"),
        Space(i) => return format!("zhi.workspace.{i}.{d}.{ordinal}"),
        Choose(i) => return format!("zhi.tab.{i}.{d}.{ordinal}"),
        Close(i) => return format!("zhi.close-tab.{i}.{d}.{ordinal}"),
        Quick(g, i) => return format!("zhi.link.{g}.{i}.{d}.{ordinal}"),
        Show(Sheet::Create) => "workspace-new",
        Show(Sheet::Spaces) => "workspaces",
        Show(Sheet::Engine) => "engines",
        Show(Sheet::Home) => "home-settings",
        NewTab => "tab-new",
        NewWindow => "new-window",
        Private => "private-window",
        Exit => "window-close",
        Full => "full",
        Minimize => "minimize",
        Maximize => "maximize",
        ToggleHome => "focus-home",
        Create => "create",
        Float => "float",
        OpenAll => "manage",
        Dismiss => "dismiss",
        Back => "back",
        Undock => "undock",
        Dock(crate::prefs::Side::Left) => "dock-left",
        Dock(_) => "dock-right",
        SaveNote => "save-note",
        SaveStar => "save-star",
        Excerpt => "excerpt",
        Takeover(_) => "take-back",
        Bridge(_) => "bridge",
        Find(_) => "find",
        Pick(crate::ui::Pick::Style) => "style",
        Accept(_) => "accept",
        _ => "action",
    };
    format!("zhi.{code}.{d}.{ordinal}")
}
fn current(h: &Hit, ui: &Shell) -> bool {
    let c = ui.shared.borrow();
    if !c.life.interactive() || c.parking_window(ui.id) {
        return false;
    }
    if h.depth < 2
        && !ui.stack.is_empty()
        && !ui.map_only()
        && (ui.stack.last().is_some_and(|l| l.what.modal()) || !h.action.primary())
    {
        return false;
    }
    ui.hits.iter().any(|v| {
        v.spot == h.spot
            && v.action == h.action
            && v.label == h.label
            && v.depth == h.depth
            && v.r == h.r
    })
}
impl Shell {
    pub fn control_node(
        &self,
        h: Hit,
        ordinal: usize,
        key_active: bool,
        cx: &mut Cx,
    ) -> impl IntoElement + use<> {
        let mut selected = None;
        let mut label = h.label.clone();
        let mut key = String::new();
        let mut toggle = None;
        let mut role = g::Role::Button;
        let mut description = None;
        let r = h.r;
        match &h.action {
            Intent::Space(id) => {
                role = g::Role::Tab;
                selected = Some(self.ws == *id);
                label = format!("工作区 · {}", label.trim());
                if let Some(item) = self.shared.borrow().b.space(*id) {
                    description = Some(format!("{} · 右键管理工作区", item.icon))
                }
            }
            Intent::Choose(id) => {
                role = g::Role::Tab;
                selected = Some(
                    self.context_tab(&self.shared.borrow().b)
                        .is_some_and(|tab| tab.id == *id),
                );
            }
            Intent::Tool(tool) => {
                let c = self.shared.borrow();
                let v = c.b.prefs.shortcuts.tool_key(*tool);
                if !v.is_empty() {
                    key = v
                }
                if *tool == Tool::More {
                    label = "更多工具".into()
                }
            }
            Intent::Show(Sheet::Spaces) => label = "全部工作区".into(),
            Intent::Quick(..) | Intent::Bookmark(..) | Intent::Navigate(..) => role = g::Role::Link,
            _ => {}
        }
        if let Some((name, value)) = label.rsplit_once("  ")
            && matches!(value, "开" | "关")
            && h.depth > 0
        {
            toggle = Some(value == "开");
            role = g::Role::Switch;
            label = name.into();
        }
        let weak = cx.weak_entity();
        let focus = weak.clone();
        let command = h.clone();
        let mut node = div()
            .id(("button", ordinal))
            .absolute()
            .left(px(r.x))
            .top(px(r.y))
            .w(px(r.w))
            .h(px(r.h))
            .role(role)
            .aria_label(label)
            .accessibility_id(ident(&h.action, h.depth, ordinal))
            .cursor_pointer()
            .on_a11y_action(g::AccessibleAction::Click, move |_, w, cx| {
                let _ = weak.update(cx, |ui, cx| {
                    ui.in_surface(w, cx, |s, w, cx| {
                        if current(&command, s) {
                            s.run(command.action.clone(), command.r, command.depth, w, cx)
                        }
                    })
                });
            })
            .on_a11y_action(g::AccessibleAction::Focus, move |_, w, cx| {
                let _ = focus.update(cx, |ui, cx| {
                    ui.in_surface(w, cx, |s, w, cx| {
                        if current(&h, s) {
                            s.for_shell(w, cx);
                            s.using_dock = h.depth == 1 && s.dock.is_some();
                            s.keyboard = Some(h.mark());
                            cx.notify()
                        }
                    })
                });
            });
        if let Some(selected) = selected {
            node = node.aria_selected(selected)
        }
        if let Some(on) = toggle {
            node = node.aria_toggled(g::Toggled::from(on))
        }
        if let Some(desc) = description {
            node = node.aria_description(desc)
        }
        if key_active {
            node = node.aria_active_descendant()
        }
        if !key.is_empty() {
            node = node.aria_keyshortcuts(key)
        }
        node
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn never_label_with_parameters() {
        let key = ident(&Intent::Copy("private material".into()), 2, 7);
        assert_eq!(key, "zhi.action.2.7");
        assert_eq!(field_id(Field::Secret), "zhi.field.credential")
    }
}
