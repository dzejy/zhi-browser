use super::*;
fn page(name: &str) -> Sheet {
    use Tool::*;
    Sheet::Tool(match name {
        "settings" => Settings,
        "history" => History,
        "downloads" => Downloads,
        "bookmarks" => Bookmarks,
        "extensions" => Extensions,
        "themes" => Theme,
        "notes" | "library" => Library,
        "tasks" => Tasks,
        "privacy" => Privacy,
        "network" => Proxy,
        "about" => Help,
        "performance" => Performance,
        "agents" => Agent,
        "scripts" => Scripts,
        "ai" => Ai,
        "shortcuts" => return Sheet::Keyboard,
        "commands" => return Sheet::Center(View::Commands),
        _ => return Sheet::Center(View::Directory),
    })
}
pub fn title(url: &str) -> String {
    match navigation::internal(url) {
        Some("newtab") => "新标签页".into(),
        Some("blank") => "空白页".into(),
        Some(key) => page(key).name().into(),
        None => navigation::host(url),
    }
}
impl Shell {
    pub fn pause_page(&mut self, l: &Layer, c: &Core) {
        if let Ok(tab) = c.b.resolve(l.target)
            && tab.internal()
        {
            self.center.paused = Some((l.target, tab.url.clone()))
        }
    }
    pub fn center_idle(&mut self, w: &mut Window, cx: &mut Cx) {
        if !self.surfaces.form.main() || self.portal.active {
            return;
        }
        self.report_ready(cx);
        let shared = self.shared.clone();
        let mut c = shared.borrow_mut();
        let current =
            c.b.current(self.ws)
                .filter(|t| t.internal() && t.url != HOME && t.url != "zhi://blank")
                .map(|t| (t.target(), t.url.clone()));
        if self.center.last != current {
            self.center.paused = None;
            self.center.last = current.clone();
            self.center.selected.retain(|id, _| c.b.tab(*id).is_some());
            if self
                .stack
                .first()
                .is_some_and(|l| l.internal && current.as_ref().is_none_or(|v| l.target != v.0))
            {
                self.transfer_close(w, cx);
                self.clear_secrets(w, cx);
                self.stack.clear();
                self.ui_dirty = true;
            }
        }
        if current.is_none()
            || self.center.paused == current
            || self.pressed.is_some()
            || !self.stack.is_empty()
            || self.surfaces.lens.is_some()
            || self.using_dock
            || self.parking.is_some()
            || self.focused(w, cx).is_some()
        {
            return;
        }
        let Some((target, url)) = current else { return };
        let Some(key) = navigation::internal(&url) else {
            return;
        };
        let sheet = page(key);
        if self.dock.as_ref().is_some_and(|v| v.1.what == sheet)
            || sheet.tool().is_some_and(|t| self.portal.separate(t))
        {
            self.center.paused = Some((target, url));
            return;
        }
        self.center.mounting = true;
        let result = self.show(&mut c, sheet, entry(Op::Reopen), self.grid.page, 0, w, cx);
        self.center.mounting = false;
        if let Err(error) = result {
            self.center.paused = Some((target, url));
            self.say(error)
        }
        cx.notify()
    }
    /// Empty state for an explicitly collapsed page. All actions keep the
    /// current document identity or intentionally open an internal destination.
    pub fn internal(&self, plane: &mut Plane, p: Palette, c: &Core, t: &Tab, r: Rect, _cx: &Cx) {
        let Some(key) = navigation::internal(&t.url) else {
            return;
        };
        let sheet = page(key);
        plane.art.box_(r, 0., p.base);
        let width = (r.w - 48.).clamp(176., 734.);
        let hero = r.mid(width, r.h.min(398.));
        let mark = hero.top(54.).left(54.);
        if p.lumen {
            plane
                .art
                .sheen(mark, 15., 0xe84d6aff, 0x710d35ff, 154., 0xffffff9a);
            plane
                .art
                .word(mark, "Z", LATIN, 31., 800., WHITE, g::TextAlign::Center)
        } else {
            plane.art.box_(mark.left(5.), 0., p.focus);
            plane.art.word(
                mark.skip(5.),
                "Z",
                LATIN,
                32.,
                500.,
                p.text,
                g::TextAlign::Center,
            )
        }
        plane
            .art
            .left(hero.skip(70.).top(54.), sheet.name(), 24., 640., p.text);
        let env =
            c.b.env(t.environment)
                .map_or("当前身份", |e| e.name.as_str());
        let label = if self.portal.separate(sheet.tool().unwrap_or(Tool::Menu)) {
            "该工具已在独立窗口打开"
        } else if self.dock.as_ref().is_some_and(|v| v.1.what == sheet) {
            "该工具正在停靠，取消停靠后可在这里展开"
        } else if c.b.private(t.id) {
            "无痕窗口 · 部分个人资料不可用"
        } else {
            "本机管理页"
        };
        plane.art.left(
            hero.below(63.).top(32.),
            format!("{env}    {label}"),
            14.,
            480.,
            p.muted,
        );
        let call = hero.below(111.).top(44.);
        let action = if self.portal.separate(sheet.tool().unwrap_or(Tool::Menu)) {
            Intent::Show(sheet)
        } else {
            entry(Op::Reopen)
        };
        plane.key(p, call.left(width.min(208.)), action, "展开管理页", true);
        let area = hero.below(189.);
        let cols = if width > 484. { 3 } else { 2 };
        let width = width / cols as f32;
        for (i, (name, url)) in [
            ("设置", "settings"),
            ("书签", "bookmarks"),
            ("历史", "history"),
            ("下载", "downloads"),
            ("命令", "commands"),
            ("全部工具", "all"),
        ]
        .iter()
        .enumerate()
        {
            let cell = area
                .pos(
                    (i % cols) as f32 * width,
                    (i / cols) as f32 * 50.,
                    width,
                    47.,
                )
                .inset(3., 2.);
            if cell.fits(area) {
                plane.key(
                    p,
                    cell,
                    Intent::Navigate(format!("zhi://{url}"), true),
                    name,
                    false,
                )
            }
        }
    }
    /// A full management surface keeps room for an index. Its detail area is
    /// still the exact same Panel and same batch or request as in a popover.
    pub fn index_area(
        &self,
        pane: &mut Plane,
        layer: &Layer,
        p: Palette,
        c: &Core,
        area: Rect,
    ) -> Rect {
        let wide = area.w >= 812. && area.h >= 400.;
        let inner = area.mid(area.w.min(if wide { 1210. } else { 774. }), area.h);
        if !wide {
            return inner;
        }
        let rail = inner.left(if p.lumen { 222. } else { 210. });
        let cancel = entry(Op::ClosePage);
        let title = rail.inset(12., 0.).top(72.);
        if p.lumen {
            pane.art
                .sheen(rail, 0., mix(p.panel, p.focus, 0.10), p.panel, 170., CLEAR);
            let logo = title.left(37.).mid(33., 33.);
            pane.art
                .sheen(logo, 10., 0xed5770ff, 0x6d162eff, 143., 0xffffff54);
            pane.art
                .word(logo, "Z", LATIN, 20., 760., WHITE, g::TextAlign::Center);
            pane.art
                .left(title.skip(50.), "智浏览器", 18., 650., p.text)
        } else {
            pane.art.box_(rail, 0., p.panel);
            pane.art.box_(title.left(4.).inset(0., 26.), 1., p.focus);
            pane.art
                .left(title.skip(21.), "智浏览器", 17., 560., p.text)
        }
        let ws = c.b.space(layer.target.workspace);
        let account = ws.map_or("已关闭", |v| v.name.as_str());
        pane.art.left(
            rail.below(62.).top(31.).inset(19., 0.),
            account,
            12.,
            510.,
            p.muted,
        );
        let controls = rail.inset(9., 0.).below(105.).cut(52.);
        let count = if layer.what == Sheet::Tool(Tool::Settings) {
            settings::GROUPS.len()
        } else {
            6
        };
        let step = (controls.h / count as f32).clamp(32., 48.);
        for i in 0..count {
            let (text, hot, action) = if layer.what == Sheet::Tool(Tool::Settings) {
                (settings::GROUPS[i], layer.mode == i, entry(Op::Pick(i)))
            } else {
                let (label, url) = [
                    ("资料库", "library"),
                    ("书签", "bookmarks"),
                    ("下载", "downloads"),
                    ("命令目录", "commands"),
                    ("设置", "settings"),
                    ("全部工具", "all"),
                ][i];
                let active = page(url) == layer.what;
                (
                    label,
                    active,
                    if active {
                        Intent::None
                    } else {
                        Intent::Navigate(format!("zhi://{url}"), true)
                    },
                )
            };
            let field = controls.below(i as f32 * step).top(step).inset(0., 1.5);
            if !field.fits(controls) {
                continue;
            }
            if hot || pane.hot(&action) {
                if p.lumen {
                    pane.art.sheen(
                        field,
                        9.,
                        mix(p.raised, p.focus, 0.21),
                        p.raised,
                        119.,
                        p.line,
                    )
                } else {
                    pane.art.box_(field, 4., p.soft)
                }
                if hot {
                    pane.art.box_(field.left(3.).inset(0., 5.), 1.5, p.focus)
                }
            }
            let n = field.left(40.);
            pane.art.word(
                n,
                format!("{:02}", i + 1),
                LATIN,
                12.,
                500.,
                if hot { p.focus } else { p.muted },
                g::TextAlign::Center,
            );
            pane.art.left(
                field.skip(43.),
                text,
                14.,
                if hot { 630. } else { 450. },
                p.text,
            );
            pane.hit(field, action, text)
        }
        let back = if layer.internal {
            cancel
        } else {
            Intent::Panel(crate::portals::Op::Back)
        };
        pane.key(
            p,
            rail.inset(12., 0.).last(47.).inset(0., 5.),
            back,
            if layer.internal {
                "收起管理页"
            } else {
                "返回原面板"
            },
            false,
        );
        inner.skip(rail.w + if p.lumen { 12. } else { 1. })
    }
}
