//! Settings, action catalogue and management pages share the same actions and
//! controls as the near-button tools. URLs can select a section, never perform
//! a mutating operation or grant a capability.
use crate::{
    configuration::Receipt,
    geometry::Rect,
    model::*,
    navigation::{self, HOME},
    paint::*,
    panel::{Panel, Tone},
    portals::Presentation,
    prefs::{self, Style, Tool},
    runtime::Core,
    search,
    shell::{Cx, Shell},
    shortcuts::{self, CATALOG},
    ui::*,
};
use gpui::{self as g, Window};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, time::Instant};
use zhi_intelligence::Target;
mod commands;
mod page;
mod settings;
mod stats;
pub(crate) mod update;
pub use commands::pin_tool;
pub use page::title;
pub use settings::{DEFAULT_MENU, code as context_code, valid_menu};
pub use stats::Totals;

#[derive(Default)]
pub struct Center {
    pub mounting: bool,
    paused: Option<(Target, String)>,
    selected: HashMap<Id, usize>,
    last: Option<(Target, String)>,
    status: Option<std::sync::mpsc::Receiver<Fallible<String>>>,
    pub diagnostic: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Directory,
    Commands,
    Action(usize),
    System,
    Statistics,
    Diagnostics,
    Licenses,
    Files,
    Context,
}
impl View {
    pub fn name(self) -> &'static str {
        match self {
            Self::Directory => "全部工具",
            Self::Commands => "命令目录",
            Self::Action(_) => "动作详情",
            Self::System => "Windows 默认应用",
            Self::Statistics => "本地统计",
            Self::Diagnostics => "诊断与版本",
            Self::Licenses => "组件与许可",
            Self::Files => "主页与打开方式",
            Self::Context => "右键菜单",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub enum Favorite {
    Tool(Tool),
    Command(String),
}
impl Favorite {
    pub fn valid(&self) -> bool {
        match self {
            Self::Tool(tool) => !matches!(tool, Tool::Menu | Tool::More),
            Self::Command(s) => CATALOG.iter().any(|v| v.0 == s),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    Pick(usize),
    Pin(Favorite),
    Execute(usize),
    Reopen,
    DefaultApps,
    HomeReset,
    Diagnostic,
    Update(update::Action),
    Licenses,
    Context(u8, i8),
    StatsReset,
    ClosePage,
}
pub fn entry(v: Op) -> Intent {
    Intent::Center(v)
}
pub fn show(v: View) -> Intent {
    Intent::Show(Sheet::Center(v))
}
pub fn at(s: Sheet) -> Intent {
    Intent::Show(s)
}
fn button(m: &mut Panel, icon: &str, label: &str, note: &str, screen: View) {
    m.button(icon, label, note, show(screen))
}
impl Shell {
    pub fn center_open(
        &mut self,
        c: &Core,
        l: &mut Layer,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Option<Field> {
        match l.what {
            Sheet::Center(View::Directory | View::Commands) | Sheet::Tool(Tool::Settings) => {
                self.set(Field::SettingsQuery, "", w, cx);
                if self.center.mounting {
                    l.mode = self
                        .center
                        .selected
                        .get(&l.target.tab)
                        .copied()
                        .unwrap_or(0)
                }
                if !self.center.mounting && l.what == Sheet::Center(View::Commands) {
                    return Some(Field::SettingsQuery);
                }
            }
            Sheet::Center(View::Files) => self.set(
                Field::Start,
                c.b.prefs.start.as_deref().unwrap_or(""),
                w,
                cx,
            ),
            _ => {}
        }
        None
    }
    pub fn center_contents(&self, c: &Core, l: &Layer, m: &mut Panel, cx: &Cx, v: View) {
        match v {
            View::Commands | View::Action(_) | View::Directory => self.catalogue(c, l, m, cx, v),
            View::System | View::Files | View::Context => self.system_setup(c, l, m, cx, v),
            View::Statistics | View::Diagnostics | View::Licenses => self.about(c, l, m, v),
        }
    }
    pub fn center_action(
        &mut self,
        c: &mut Core,
        op: Op,
        r: Rect,
        d: u8,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Fallible {
        let layer = self.visible_layer().cloned();
        let owner = self.id;
        match op {
            Op::Pick(i) => {
                if i >= settings::GROUPS.len() {
                    return Err("找不到设置分区".into());
                }
                let item = self
                    .stack
                    .last_mut()
                    .or_else(|| self.dock.as_mut().map(|v| &mut v.1))
                    .filter(|l| l.what == Sheet::Tool(Tool::Settings))
                    .ok_or("设置页已关闭")?;
                item.mode = i;
                item.scroll = 0.;
                if item.internal {
                    self.center.selected.insert(item.target.tab, i);
                }
                self.set(Field::SettingsQuery, "", w, cx);
                self.for_shell(w, cx)
            }
            Op::ClosePage => {
                let l = layer.filter(|l| l.internal).ok_or("原页已收起")?;
                self.pause_page(&l, c);
                self.stack.pop();
                self.for_shell(w, cx)
            }
            Op::Reopen => {
                self.center.paused = None;
                self.stack.clear();
                self.for_shell(w, cx)
            }
            Op::Pin(k) => {
                if !k.valid() {
                    return Err("此动作不可固定".into());
                }
                if self.context_tab(&c.b).is_none_or(|t| c.b.private(t.id)) {
                    return Err("请在普通窗口修改个人快捷菜单".into());
                }
                let before = c.b.prefs.quick_menu.clone();
                let pin = !before.contains(&k);
                return c.configure(
                    owner,
                    Receipt {
                        label: if pin {
                            "已固定到超级菜单"
                        } else {
                            "已从超级菜单取消固定"
                        },
                        ..Default::default()
                    },
                    move |b| {
                        if b.prefs.quick_menu != before {
                            return Err("其他窗口已修改快捷菜单".into());
                        }
                        if pin && before.len() >= 20 {
                            return Err("快捷菜单已满，请先移除一项".into());
                        }
                        if pin {
                            b.prefs.quick_menu.insert(0, k.clone())
                        } else {
                            b.prefs.quick_menu.retain(|q| *q != k)
                        }
                        Ok(())
                    },
                );
            }
            Op::Execute(i) => {
                let (id, ..) = *CATALOG.get(i).ok_or("命令已移除")?;
                if let Some(l) = layer
                    && self
                        .context_tab(&c.b)
                        .is_none_or(|t| t.target() != l.target)
                {
                    return Err("原标签或身份已变化，请在目标网页重新打开命令".into());
                }
                if search::requires_review(id) {
                    return self.show(c, Sheet::Global(i), entry(Op::Execute(i)), r, d, w, cx);
                }
                let next = self.command_for(c, id)?;
                self.stack.clear();
                return self.execute(c, next, r, 0, w, cx);
            }
            Op::DefaultApps => settings::default_apps(w)?,
            Op::HomeReset => {
                let prior = c.b.prefs.start.clone();
                return c.configure(
                    self.id,
                    Receipt {
                        label: "主页按钮已恢复为新标签页",
                        close: layer.map(|l| l.since),
                        ..Default::default()
                    },
                    move |b| {
                        if prior != b.prefs.start {
                            return Err("其他窗口已修改主页".into());
                        }
                        b.prefs.start = None;
                        Ok(())
                    },
                );
            }
            Op::Update(a) => {
                let t = layer.as_ref().ok_or("请在诊断与版本页核对更新")?.target;
                if self.context_tab(&c.b).map(Tab::target) != Some(t) {
                    return Err("请回到原页面".into());
                }
                c.update_action(t, a)?;
                c.repaint();
            }
            Op::Diagnostic => return self.save_report(c),
            Op::Licenses => stats::license_folder(w)?,
            Op::StatsReset => {
                return self.show(
                    c,
                    Sheet::Confirm(Confirm::ResetStats),
                    entry(Op::StatsReset),
                    r,
                    d,
                    w,
                    cx,
                );
            }
            Op::Context(index, amount) => return self.context_edit(c, index, amount),
        }
        Ok(())
    }
}
