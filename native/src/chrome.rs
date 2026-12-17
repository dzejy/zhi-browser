pub(crate) mod light;
use crate::{
    geometry::{Grid, Rect, rect},
    model::*,
    paint::*,
    prefs::{Layout, Tool},
    runtime::Core,
    ui::{Field, Intent, Plane, Sheet, Zone},
};
use gpui::TextAlign;
use std::time::Instant;
#[derive(Default)]
pub struct Chrome {
    pub space_offset: usize,
    pub hot_edge: f32,
    pub rail_edge: Option<bool>,
    pub edge_hide_since: Option<Instant>,
    pub space_gesture: SpaceGesture,
    pub tab_offset: usize,
    pub mark_offset: usize,
    pub active: Id,
    pub changed: Option<Instant>,
    pub switch: Option<Instant>,
    pub last: Id,
    pub space_box: Rect,
    pub tab_box: Rect,
    pub overflow: Vec<Tool>,
    pub web_full: bool,
    pub top: bool,
    pub full: bool,
}
impl Chrome {
    pub fn animating(&self) -> bool {
        self.changed.is_some_and(|t| t.elapsed().as_millis() < 650)
            || self.switch.is_some_and(|t| t.elapsed().as_millis() < 640)
    }
    pub fn draw(
        &mut self,
        l: &mut Plane,
        p: Palette,
        g: &Grid,
        c: &Core,
        ws: Id,
        win: Id,
        focused: Option<Field>,
        maximized: bool,
        layout: &Layout,
    ) {
        let b = &c.b;
        let Some(w) = b.space(ws) else { return };
        let Some(t) = b.current(ws) else { return };
        if self.last != ws {
            self.space_offset = b
                .workspaces
                .iter()
                .filter(|s| s.window == win)
                .position(|s| s.id == ws)
                .unwrap_or_default()
                .saturating_sub(1);
            self.last = ws;
            self.switch = Some(Instant::now())
        }
        if self.active != t.id {
            self.active = t.id;
            self.changed = Some(Instant::now())
        }
        if !g.title.visible() {
            self.space_box = Rect::default();
            self.tab_box = Rect::default();
            return;
        }
        l.zone = Zone::Title;
        let title = g.title;
        self.overflow = g.hidden.clone();
        l.art.sheen(
            title,
            0.,
            mix(p.base, BLACK, if p.dark { 0.12 } else { 0.018 }),
            p.base,
            95.,
            CLEAR,
        );
        l.hit(title, Intent::Move, "拖动窗口");
        let cw = if g.screen.w < 780. { 34. } else { 44. };
        let wctrl = title.tail(cw * 3.);
        for (j, intent) in [Intent::Minimize, Intent::Maximize, Intent::Exit]
            .into_iter()
            .enumerate()
        {
            let a = wctrl.skip(j as f32 * cw).left(cw);
            let hot = l.hot(&intent);
            let red = j == 2 && hot;
            if hot {
                l.art.box_(a, 0., if red { 0xda2e3fff } else { p.raised })
            }
            let r = a.mid(11., 11.);
            let ink = if red { WHITE } else { p.text };
            match j {
                0 => l.art.box_(r.last(1.3), 0., ink),
                1 => {
                    if maximized {
                        l.art.edge(r.pad(1.).moved(1.5, -1.5), 0., CLEAR, ink, 1.1)
                    }
                    l.art.edge(
                        if maximized {
                            r.pad(1.).moved(-1.5, 1.5)
                        } else {
                            r
                        },
                        0.5,
                        if hot { p.raised } else { p.base },
                        ink,
                        1.1,
                    )
                }
                _ => {
                    l.art
                        .line(&[(r.x, r.y), (r.right(), r.bottom())], 1.35, ink);
                    l.art
                        .line(&[(r.right(), r.y), (r.x, r.bottom())], 1.35, ink)
                }
            }
            l.hit(a, intent, ["最小化", "还原或最大化", "关闭窗口"][j])
        }
        let step = if g.screen.w < 850. {
            34.
        } else if p.lumen {
            g.title_step + 6.
        } else {
            g.title_step + 1.
        };
        let count = if title.w >= 1200. {
            layout.title.len()
        } else if title.w >= 940. {
            4
        } else if title.w >= 730. {
            2
        } else {
            1
        };
        let mut end = wctrl.x - 8.;
        for &tool in layout.title.iter().rev() {
            if layout.hidden.contains(&tool) {
                continue;
            }
            let used = (wctrl.x - end - 8.) / step;
            if (used + 0.2) as usize >= count || end < 420. {
                if !self.overflow.contains(&tool) {
                    self.overflow.push(tool)
                }
                continue;
            }
            end -= step;
            let cell = rect(end, title.y, step, title.h).inset(2.5, 4.);
            self.tool(l, p, cell, tool, c, t, true);
        }
        // These controls have a fixed place before the user's title tools.
        // Use compact hit areas on narrow screens without overlapping tab drags.
        let cell = if title.w < 850. { 31. } else { 40. };
        for index in [1, 0] {
            end -= cell;
            self.extension(
                l,
                p,
                rect(end, title.y, cell, title.h).inset(1., 4.),
                c,
                index,
            );
        }
        let leading = title.inset(10., 0.).trim(title.right() - end);
        let z = leading.left(g.title_step).inset(0., 3.);
        self.primary(
            l,
            p,
            z,
            Intent::Full,
            "Z",
            "全屏或退出全屏",
            0x84394aff,
            true,
        );
        let start = z.right() + if p.lumen { 12. } else { 6. };
        let band = rect(start, title.y, (end - start - 7.).max(0.), title.h);
        let budget = (band.w * 0.41).clamp(122., 570.);
        let spaces = if g.rail.visible() {
            self.workspaces(l, p, g.rail.top(title.h).inset(5., 0.), b, ws, win, true);
            0.
        } else {
            self.workspaces(l, p, band.left(budget), b, ws, win, false)
        };
        let tabs = if g.rail.visible() {
            g.rail.below(title.h + 4.).inset(5., 4.)
        } else {
            band.skip(spaces + 12.)
        };
        self.tabs(l, p, tabs, c, w, layout, g.rail.visible());
        self.tab_box = tabs;
        if g.rail.visible() {
            let band = band.inset(6., 0.);
            let s = if t.act.controlled {
                "授权中  ·  立即取回"
            } else {
                t.display()
            };
            l.art.left(
                band.trim(4.),
                s,
                14.,
                600.,
                if t.act.controlled { p.warn } else { p.muted },
            );
            if t.act.controlled {
                l.hit(band, Intent::Takeover(t.id), "立即取回控制权")
            }
        }
        l.zone = Zone::Toolbar;
        self.toolbar(l, p, g, c, t, focused);
        l.zone = Zone::Bookmarks;
        if g.bookmarks.visible() {
            self.bookmarks(l, p, g, c, t)
        }
        l.zone = Zone::Canvas;
    }
    fn primary(
        &self,
        l: &mut Plane,
        p: Palette,
        r: Rect,
        id: Intent,
        s: &str,
        label: &str,
        color: Ink,
        active: bool,
    ) {
        let hot = l.hot(&id);
        let down = l.down(&id);
        let animated = !p.reduced && down;
        let face = if animated {
            r.pad(1.4).moved(0., 1.)
        } else {
            r
        };
        if p.lumen {
            let a = if active {
                mix(color, WHITE, if hot { 0.26 } else { 0.083 })
            } else {
                mix(p.base, color, 0.45)
            };
            let b = mix(
                color,
                0x201c24ff,
                if active {
                    if color == 0x84394aff { 0.81 } else { 0.25 }
                } else {
                    0.70
                },
            );
            if hot {
                l.art.shade(face, 5., opacity(color, 132), 12., 2.)
            }
            l.art
                .sheen(face, 5., a, b, 132., opacity(mix(WHITE, color, 0.33), 88));
            l.art
                .box_(face.last(1.2).inset(2., 0.), 0.6, opacity(color, 231));
            if active {
                l.art.box_(face.top(1.).inset(4., 0.), 0.5, 0xffffff45)
            }
        } else {
            l.art.edge(
                face,
                5.,
                if active {
                    p.soft
                } else if hot {
                    p.raised
                } else {
                    p.panel
                },
                if active { p.accent } else { p.line },
                1.,
            );
            if active {
                l.art.box_(face.last(2.5).inset(8., 0.), 1.2, color)
            }
        }
        if s == "Z" || s == "+" {
            l.art.word(
                face.moved(0., -1.),
                s,
                LATIN,
                if p.lumen {
                    face.h * 0.57
                } else {
                    face.h * 0.51
                },
                if p.lumen { 780. } else { 480. },
                if p.lumen { WHITE } else { p.text },
                TextAlign::Center,
            )
        } else {
            l.art.word(
                face,
                s,
                EMOJI,
                (face.h * if p.lumen { 0.59 } else { 0.49 }).min(27.),
                500.,
                WHITE,
                TextAlign::Center,
            )
        }
        l.hit(r, id, label)
    }
    fn workspaces(
        &mut self,
        l: &mut Plane,
        p: Palette,
        r: Rect,
        b: &Browser,
        ws: Id,
        win: Id,
        vertical: bool,
    ) -> f32 {
        let spaces = b
            .workspaces
            .iter()
            .filter(|w| w.window == win)
            .collect::<Vec<_>>();
        let step = (r.h - 1.)
            .min(if vertical { 42. } else { 48. })
            .min(r.w / 3.)
            .max(27.);
        let overflow = step * (spaces.len() + 1) as f32 > r.w;
        let max_items = ((r.w / step).floor() as usize)
            .saturating_sub(if overflow { 2 } else { 1 })
            .max(1);
        self.space_offset = self
            .space_offset
            .min(spaces.len().saturating_sub(max_items));
        let mut visible = spaces
            .iter()
            .skip(self.space_offset)
            .take(max_items)
            .copied()
            .collect::<Vec<_>>();
        if visible.iter().all(|v| v.id != ws)
            && let Some(current) = b.space(ws)
        {
            visible.pop();
            visible.push(current)
        }
        let mut x = r.x;
        let inset = if p.lumen { 2.1 } else { 0.7 };
        if !p.lumen {
            let w = step * (visible.len() + if overflow { 2 } else { 1 }) as f32;
            l.art.edge(r.left(w).inset(0., 3.), 7., p.panel, p.line, 1.)
        }
        for w in visible {
            let a = rect(x, r.y, step, r.h).inset(inset, 3.);
            self.primary(
                l,
                p,
                a,
                Intent::Space(w.id),
                &w.icon,
                &b.project_label(w.id),
                solid(w.color),
                w.id == ws,
            );
            if let Some(e) = b.env(w.environment)
                && (e.private || !e.proxy.is_empty())
            {
                let ink = if e.private {
                    0xd59dffff
                } else if e.ready() {
                    p.good
                } else {
                    p.warn
                };
                l.art
                    .edge(a.tail(9.).last(9.).moved(-1., -1.), 4.5, ink, p.panel, 1.)
            }
            x += step
        }
        if overflow {
            let a = rect(x, r.y, step, r.h).inset(inset, 3.);
            l.key(p, a, Intent::Show(Sheet::Spaces), "···", false);
            x += step;
        }
        let plus = rect(x, r.y, step, r.h).inset(inset, 3.);
        self.primary(
            l,
            p,
            plus,
            Intent::Show(Sheet::Create),
            "+",
            "新建工作区",
            0x84394aff,
            true,
        );
        self.space_box = r.left(x + step - r.x);
        x + step - r.x
    }
    fn tabs(
        &mut self,
        l: &mut Plane,
        p: Palette,
        r: Rect,
        c: &Core,
        w: &Workspace,
        layout: &Layout,
        vertical: bool,
    ) {
        let b = &c.b;
        let mut tabs = b.in_space(w.id).collect::<Vec<_>>();
        tabs.sort_by_key(|t| t.tier);
        let plus = if vertical {
            36.
        } else {
            (r.h + 1.).min(r.w * 0.35)
        };
        let full = if vertical { r.h } else { r.w };
        let short = (b.prefs.hands.pinned_width as f32).clamp(40., 82.);
        let sizes = tabs
            .iter()
            .map(|t| {
                if vertical {
                    40.
                } else if t.tier == Tier::Favorite {
                    short
                } else {
                    110.
                }
            })
            .collect::<Vec<f32>>();
        let active = tabs.iter().position(|t| t.id == w.active);
        // Keep the active tab in the strip when the available span changes.
        // Between resizes, let the user scroll to other tabs without snapping back.
        let resized = self.tab_box.w != r.w || self.tab_box.h != r.h;
        let reveal = if resized || self.changed.is_some_and(|t| t.elapsed().as_millis() < 100) {
            active
        } else {
            None
        };
        let (offset_index, lengths, overflow_size) = visible_tabs(
            &sizes,
            full,
            plus,
            self.tab_offset,
            reveal,
            layout.tabs as f32,
            vertical,
        );
        self.tab_offset = offset_index;
        let overflow = overflow_size > 0.;
        let mut offset = 0.;
        let box_at = |n: f32, len: f32| {
            if vertical {
                r.below(n).top(len)
            } else {
                r.skip(n).left(len)
            }
        };
        for (t, unit) in tabs.iter().skip(self.tab_offset).zip(lengths) {
            let a = box_at(offset, unit);
            let face = if vertical {
                a.inset(0., 1.5)
            } else {
                a.below(4.).inset(1.3, 0.)
            };
            let active = w.active == t.id;
            let hot = l.hot(&Intent::Choose(t.id));
            if active {
                if p.lumen {
                    let c1 = if p.dark {
                        mix(p.base, WHITE, 0.065)
                    } else {
                        WHITE
                    };
                    l.art
                        .sheen(face, 8., c1, mix(p.base, p.focus, 0.078), 175., 0xffffff0c);
                    let now = Instant::now();
                    let age = self
                        .changed
                        .map_or(1., |then| now.duration_since(then).as_secs_f32());
                    light::active(l, face, p, age, t.act.loading, c.life.low_power);
                } else {
                    l.art.edge(face.inset(0., 2.), 6., p.raised, p.line, 1.);
                    l.art.box_(face.left(3.).inset(0., 6.), 1.5, p.focus)
                }
            } else if hot {
                l.art.box_(face, 6., p.raised)
            }
            if b.selected.contains(&t.id) {
                l.art
                    .edge(face.pad(1.), 6., opacity(p.focus, 37), p.focus, 1.3)
            }
            let ink = if active { p.text } else { p.muted };
            let akey = face.inset(9., 0.);
            let badge = if face.w < 68. {
                face.mid(18., 18.)
            } else {
                akey.left(20.).mid(18., 18.)
            };
            let private = b.private(t.id);
            if face.w >= 34. {
                if let Some(image) = c.art.get(t).filter(|_| {
                    t.glyph.is_empty() && !t.act.controlled && !private && !t.act.playing
                }) {
                    if !p.dark {
                        l.art.box_(badge.pad(-1.), 4., p.key)
                    }
                    l.art.photo(badge, 4., badge, image)
                } else {
                    l.art.box_(
                        badge,
                        5.,
                        if private {
                            0x634091ff
                        } else {
                            mix(p.base, BLACK, 0.25)
                        },
                    );
                    let marker = if t.act.controlled {
                        "A".into()
                    } else if private {
                        "◐".into()
                    } else if t.act.playing {
                        "♫".into()
                    } else if !t.glyph.is_empty() {
                        t.glyph.clone()
                    } else if t.internal() {
                        "Z".into()
                    } else if t.act.life == Life::Sleeping {
                        "z".into()
                    } else {
                        navigation_initial(&t.url)
                    };
                    l.art.word(
                        badge,
                        &marker,
                        LATIN,
                        12.,
                        750.,
                        if t.act.controlled { p.warn } else { WHITE },
                        TextAlign::Center,
                    );
                    if t.internal() {
                        l.art.box_(badge.top(1.4).inset(4., 0.), 0.7, 0xf34952ff)
                    }
                }
                if t.tier == Tier::Favorite {
                    l.art.edge(
                        badge.pad(-4.),
                        6.,
                        CLEAR,
                        if active { p.focus } else { p.line },
                        1.,
                    );
                }
            }
            if face.w >= 98. {
                let max_close = if t.tier != Tier::Today { 20. } else { 29. };
                let text = akey.skip(26.).trim(max_close);
                let title = if t.protected {
                    format!("◆ {}", t.display())
                } else if t.tier == Tier::Pinned {
                    format!("固定 · {}", t.display())
                } else {
                    t.display().to_owned()
                };
                l.art.left(
                    text,
                    title,
                    if vertical {
                        14.
                    } else if p.lumen {
                        16.
                    } else {
                        14.
                    },
                    if active { 600. } else { 450. },
                    ink,
                );
            }
            l.hit(face, Intent::Choose(t.id), t.display());
            if t.tier != Tier::Today
                && !t.start.is_empty()
                && t.start != t.url
                && (active || face.w >= 96.)
            {
                let reset = if face.w >= 85. {
                    akey.tail(24.).mid(24., 24.)
                } else {
                    face.tail(16.).top(15.)
                };
                l.art.box_(reset, 5., p.panel);
                l.art.icon(reset, "↶", 13., p.focus);
                l.hit(
                    reset,
                    Intent::Tab(t.id, crate::ui::TabAction::Reset),
                    "回到固定起点",
                )
            }
            if face.w >= 82. && t.tier == Tier::Today {
                let close = akey.tail(26.).mid(26., 26.);
                let x = Intent::Close(t.id);
                if l.hot(&x) {
                    l.art.box_(close, 6., mix(p.raised, p.bad, 0.26))
                }
                l.art.icon(close, "×", 19., ink);
                l.hit(close, x, format!("关闭 {}", t.display()))
            }
            offset += unit;
        }
        if overflow {
            let a = box_at(offset, overflow_size).pad(2.);
            l.key(p, a, Intent::Tool(Tool::Tabs), "···", false);
            offset += overflow_size;
        }
        let add = box_at(offset, plus);
        if l.hot(&Intent::NewTab) {
            l.art.box_(add.pad(3.), 8., opacity(p.bad, 32))
        }
        l.art.word(
            add,
            if vertical { "＋  新标签页" } else { "+" },
            if vertical { TEXT } else { LATIN },
            if vertical { 14. } else { 31. },
            if p.lumen { 790. } else { 540. },
            if p.dark { 0xff414bff } else { 0xcf192fff },
            TextAlign::Center,
        );
        l.hit(add, Intent::NewTab, "新标签页  Ctrl+T");
    }

    fn extension(&self, l: &mut Plane, p: Palette, r: Rect, c: &Core, index: u8) {
        let intent = Intent::ExtensionButton(index);
        let (hot, down) = (l.hot(&intent), l.down(&intent));
        let face = if down && !p.reduced {
            r.pad(1.).moved(0., 1.)
        } else {
            r
        };
        if hot || down {
            l.art.edge(
                face,
                if p.lumen { 8. } else { 5. },
                if down { p.soft } else { p.raised },
                p.line,
                1.,
            );
            if p.lumen {
                l.art.box_(face.last(1.).inset(6., 0.), 0.5, p.focus);
            }
        }
        let size = if down && !p.reduced {
            18.
        } else if p.lumen {
            21.
        } else {
            20.
        };
        let icon = face.mid(size, size);
        if let Some(image) = crate::site::companion::icon(c, index) {
            l.art.photo(icon, 4., icon, image);
        } else {
            // A fresh profile has no signed icon files yet.
            let bw = index == 0;
            l.art
                .edge(icon, 5., if bw { 0x175ddcff } else { WHITE }, p.line, 0.5);
            if bw {
                let (x, y) = (icon.cx(), icon.cy());
                l.art.line(
                    &[
                        (x - 5., y - 6.),
                        (x + 5., y - 6.),
                        (x + 5., y + 1.),
                        (x + 3., y + 4.),
                        (x, y + 6.),
                        (x - 3., y + 4.),
                        (x - 5., y + 1.),
                        (x - 5., y - 6.),
                    ],
                    1.6,
                    WHITE,
                );
                l.art.box_(rect(x - 4., y - 5., 4., 8.5), 0.5, WHITE);
            } else {
                l.art.word(
                    icon,
                    "M",
                    "Segoe UI",
                    14.,
                    750.,
                    0x1266eaff,
                    TextAlign::Center,
                );
            }
        }
        l.hit(
            r,
            intent,
            if index == 0 {
                "Bitwarden · 密码管理与自动填充"
            } else {
                "Muse · 当前标签侧栏"
            },
        );
    }

    fn tool(&self, l: &mut Plane, p: Palette, r: Rect, tool: Tool, c: &Core, t: &Tab, title: bool) {
        let id = Intent::Tool(tool);
        let hot = l.hot(&id);
        let down = l.down(&id);
        let disabled = match tool {
            Tool::Back => !t.act.back,
            Tool::Forward => !t.act.forward,
            Tool::Read | Tool::Translate | Tool::Sniff => t.internal(),
            _ => false,
        };
        let active = match tool {
            Tool::Proxy | Tool::Style => true,
            Tool::Dark => t.act.dark,
            Tool::Private => c.b.private(t.id),
            Tool::Agent => t.act.controlled,
            Tool::Downloads => t.act.transferring,
            _ => false,
        };
        let face = if !p.reduced && down {
            r.pad(2.).moved(0., 1.)
        } else {
            r
        };
        let rad = if p.lumen { 8. } else { 5. };
        if active && p.lumen {
            l.art.shade(face, rad, opacity(p.focus, 32), 14., 1.);
            let a = mix(p.raised, p.focus, if p.dark { 0.26 } else { 0.12 });
            let b = mix(p.panel, p.selected, if p.dark { 0.69 } else { 0.16 });
            l.art.sheen(
                face,
                rad,
                if hot { mix(a, p.focus, 0.23) } else { a },
                b,
                136.,
                opacity(p.focus, 56),
            );
        } else if active || hot || down {
            l.art.edge(
                face,
                rad,
                if active { p.soft } else { p.raised },
                if active { p.line } else { CLEAR },
                1.,
            )
        }
        if hot && p.lumen {
            l.art.box_(face.last(1.5).inset(6., 0.), 0.75, p.focus)
        }
        let ink = if disabled {
            mix(p.base, p.muted, 0.52)
        } else if active || hot {
            p.text
        } else {
            p.muted
        };
        let label = if tool == Tool::Style && !p.lumen {
            "雅"
        } else if tool == Tool::Dark {
            "🌙"
        } else if tool == Tool::Reload && t.act.loading {
            "×"
        } else if tool == Tool::Star
            && c.bookmarks
                .get(&t.scope())
                .is_some_and(|b| b.iter().any(|r| r.url == t.url))
        {
            "★"
        } else if tool == Tool::Proxy {
            "♢"
        } else {
            tool.icon()
        };
        let pt: f32 = if matches!(
            tool,
            Tool::Style | Tool::Note | Tool::Translate | Tool::Read
        ) {
            17.
        } else if title {
            21.
        } else if matches!(
            tool,
            Tool::Private | Tool::Home | Tool::Reload | Tool::Back | Tool::Forward | Tool::Command
        ) {
            22.
        } else {
            18.
        };
        if tool == Tool::Proxy {
            let shield = face.mid(18., 20.);
            let (x, y) = (shield.x, shield.y);
            let line = [
                (x + 9., y),
                (x + 17., y + 3.),
                (x + 17., y + 9.),
                (x + 16., y + 13.),
                (x + 13., y + 17.),
                (x + 9., y + 19.),
                (x + 5., y + 17.),
                (x + 2., y + 13.),
                (x + 1., y + 9.),
                (x + 1., y + 3.),
                (x + 9., y),
            ];
            l.art.line(&line, 1.37, ink);
            if let Some(e) = c.b.env(t.environment)
                && (e.ready() || !e.proxy.is_empty())
            {
                l.art.edge(
                    shield.tail(7.).last(7.).moved(2., 0.),
                    3.5,
                    if e.ready() { p.good } else { p.warn },
                    p.panel,
                    0.9,
                )
            }
        } else if tool == Tool::Quick {
            let a = face.mid(14., 19.);
            let (x, y) = (a.x, a.y);
            l.art.line(
                &[
                    (x + 9., y + 1.),
                    (x + 3., y + 10.),
                    (x + 10., y + 9.),
                    (x + 5., y + 18.),
                ],
                2.25,
                ink,
            )
        } else if tool == Tool::Screenshot {
            let a = face.mid(17., 16.);
            for x in [a.x, a.right()] {
                for y in [a.y, a.bottom()] {
                    let dx = if x < a.cx() { 5.2 } else { -5.2 };
                    let dy = if y < a.cy() { 4.8 } else { -4.8 };
                    l.art.line(&[(x + dx, y), (x, y), (x, y + dy)], 2., ink)
                }
            }
        } else {
            l.art.icon(face, label, pt.min(r.w * 0.64), ink)
        }
        let hint = if tool == Tool::Proxy {
            c.b.env(t.environment)
                .map(|e| format!("{} · {}  Alt+P", c.b.identity_label(e.id), e.label()))
                .unwrap_or_default()
        } else {
            format!("{}  {}", tool.label(), tool.shortcut())
        };
        l.hit(r, id, hint)
    }
    fn toolbar(
        &self,
        l: &mut Plane,
        p: Palette,
        g: &Grid,
        c: &Core,
        t: &Tab,
        focused: Option<Field>,
    ) {
        l.art.box_(g.toolbar, 0., p.base);
        if !p.lumen {
            l.art.box_(g.toolbar.top(1.), 0., p.line)
        }
        for &(tool, r) in &g.tools {
            if tool == Tool::Command || tool == Tool::History && g.toolbar.w >= 1580. {
                l.art.box_(
                    r.left(0.85).moved(-1., 0.).inset(0., 8.),
                    0.,
                    opacity(p.line, 153),
                )
            }
            self.tool(l, p, r, tool, c, t, false)
        }
        let address = g.address;
        let rad = if p.lumen { 9. } else { 6. };
        let focused_address = focused == Some(Field::Address);
        let line = if focused_address { p.accent } else { p.outline };
        let fill = if p.dark {
            mix(p.base, WHITE, 0.023)
        } else {
            WHITE
        };
        if p.lumen {
            l.art
                .sheen(address, rad, mix(fill, p.text, 0.034), fill, 178., line)
        } else {
            l.art.edge(address, rad, fill, line, 1.)
        }
        let has_identity = !t.internal() && address.w >= 235.;
        if has_identity {
            let info = address.left(36.);
            let color = if t.act.controlled {
                p.warn
            } else if t.url.starts_with("https:") {
                p.good
            } else {
                p.muted
            };
            if t.act.controlled {
                l.art.icon(info, "A", 15., color);
                l.hit(info, Intent::Takeover(t.id), "立即取回")
            } else {
                l.art.icon(info, "ⓘ", 16., color);
                l.hit(
                    info,
                    Intent::Show(Sheet::Identity(t.id)),
                    "站点、身份与线路",
                )
            }
        }
        let input = if has_identity {
            address.skip(36.)
        } else {
            address
        };
        l.padded_field(
            input,
            input
                .skip(if has_identity { 0. } else { 13. })
                .trim(9.)
                .inset(0., 3.),
            Field::Address,
            15.,
            p.text,
        );
        if t.act.loading {
            let progress = if p.reduced {
                address.w * 0.28
            } else {
                address.w
                    * (0.13 + (now().saturating_sub(t.act.loading_since) as f32 / 4200.).min(0.74))
            };
            l.art
                .box_(address.last(2.).left(progress).inset(6., 0.), 1., p.focus)
        }
        if g.search.visible() {
            let a = g.search;
            let choose = a.left((a.w * 0.44).clamp(82., 117.));
            l.art.edge(
                a,
                rad,
                if p.dark {
                    mix(p.base, BLACK, 0.09)
                } else {
                    WHITE
                },
                if focused == Some(Field::Search) {
                    p.accent
                } else {
                    p.outline
                },
                1.,
            );
            let id = Intent::Show(Sheet::Engine);
            l.art.edge(
                choose,
                rad,
                if l.hot(&id) { p.raised } else { p.panel },
                p.outline,
                1.,
            );
            let em = choose.skip(8.).left(21.).mid(19., 19.);
            l.art.box_(em, 5., WHITE);
            let (k, name, _) = c.b.engine(t.workspace);
            l.art.word(
                em,
                ["du", "b", "G", "D", "gh", "知"]
                    .get(k)
                    .copied()
                    .unwrap_or("◎"),
                if k == 5 { TEXT } else { LATIN },
                12.,
                760.,
                0x3848caff,
                TextAlign::Center,
            );
            l.art
                .left(choose.skip(34.).trim(19.), name, 13., 600., p.text);
            l.art.icon(choose.tail(21.), "▾", 13., p.muted);
            l.hit(choose, id, "选择独立搜索引擎");
            l.padded_field(
                a.skip(choose.w),
                a.skip(choose.w + 10.).trim(6.).inset(0., 3.),
                Field::Search,
                14.5,
                p.text,
            );
        }
    }
    fn bookmarks(&mut self, l: &mut Plane, p: Palette, g: &Grid, c: &Core, t: &Tab) {
        let band = g.bookmarks;
        let home = t.internal();
        let color = if home { WHITE } else { p.muted };
        l.art.box_(
            band,
            0.,
            if home {
                opacity(if p.dark { p.base } else { 0x242328ff }, 202)
            } else {
                p.panel
            },
        );
        l.art.box_(band.top(0.7), 0., opacity(p.line, 120));
        let empty = Vec::new();
        let rows = c.bookmarks.get(&t.scope()).unwrap_or(&empty);
        if rows.is_empty() {
            let hint = if c.b.private(t.id) {
                "无痕浏览  ·  不会保存到资料库"
            } else {
                "将书签添加到书签栏以便快速访问"
            };
            l.art.left(
                band.skip(16.),
                hint,
                13.5,
                450.,
                if home { 0xf4f8ffff } else { p.muted },
            );
            l.hit(band.left(316.), Intent::Tool(Tool::Bookmarks), "管理书签")
        } else {
            self.mark_offset = self.mark_offset.min(rows.len() - 1);
            let mut x = 12.;
            for b in rows.iter().skip(self.mark_offset) {
                let w = (b.title.chars().count() as f32 * 13. + 40.).clamp(90., 186.);
                if x + w + 46. > band.w {
                    break;
                }
                let a = rect(x, band.y, w, band.h).inset(2., 2.);
                let id = Intent::Bookmark(b.id);
                if l.hot(&id) {
                    l.art.box_(a, 6., opacity(color, 29))
                }
                l.art.icon(a.left(26.), "★", 13., 0xffc867ff);
                l.art.left(a.skip(27.).trim(5.), &b.title, 13., 480., color);
                l.hit(a, id, format!("{}  {}", b.title, b.url));
                x += w;
            }
            let more = band.tail(42.);
            l.art.icon(more, "»", 18., color);
            l.hit(more, Intent::Tool(Tool::Bookmarks), "全部书签")
        }
    }
}
fn navigation_initial(url: &str) -> String {
    crate::navigation::host(url)
        .trim_start_matches("www.")
        .chars()
        .next()
        .unwrap_or('·')
        .to_uppercase()
        .collect()
}

/// Resolve the strip once. The same rectangles drive painting, accessibility
/// and pointer targets. Narrow icon tabs never consume an article's width.
fn visible_tabs(
    sizes: &[f32],
    full: f32,
    plus: f32,
    offset: usize,
    reveal: Option<usize>,
    max: f32,
    vertical: bool,
) -> (usize, Vec<f32>, f32) {
    if sizes.is_empty() {
        return (0, vec![], 0.);
    }
    let free = (full - plus).max(0.);
    let more = if sizes.iter().sum::<f32>() > free {
        if vertical {
            free.min(32.)
        } else {
            (free * 0.26).min(38.)
        }
    } else {
        0.
    };
    let span = (free - more).max(0.);
    let mut start = if more > 0. {
        offset.min(sizes.len() - 1)
    } else {
        0
    };
    if let Some(index) = reveal.filter(|&v| v < sizes.len()) {
        start = start.min(index);
        let mut width = sizes[start..=index].iter().sum::<f32>();
        while start < index && width > span {
            width -= sizes[start];
            start += 1
        }
    }
    let mut lengths = vec![];
    let mut left = span;
    for &value in &sizes[start..] {
        if value > left && !lengths.is_empty() {
            break;
        }
        lengths.push(value.min(left));
        left = (left - value).max(0.)
    }
    // Fill an otherwise empty tail when tabs close, preserving the active item.
    while start > 0 && left >= sizes[start - 1] {
        start -= 1;
        lengths.insert(0, sizes[start]);
        left -= sizes[start]
    }
    let flexible = lengths.iter().filter(|&&v| v >= 109.).count();
    if !vertical && flexible != 0 {
        for v in lengths.iter_mut().filter(|v| **v >= 109.) {
            *v = (*v + left / flexible as f32).min(max)
        }
    }
    (start, lengths, more)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn favorites_and_tail_keep_secondary_actions_inside_strip() {
        let sizes = [48., 48., 110., 110., 110., 110., 110., 110., 110., 110.];
        for full in [88., 126., 263., 768., 2600.] {
            for index in 0..sizes.len() {
                let (first, v, more) = visible_tabs(&sizes, full, 40., 0, Some(index), 260., false);
                assert!(first <= index && index < first + v.len());
                assert!(v.iter().sum::<f32>() + 40. + more <= full + 0.01)
            }
        }
    }
}

#[derive(Default)]
pub struct SpaceGesture {
    last: Option<Instant>,
    drift: f32,
    consumed: bool,
}
impl SpaceGesture {
    pub fn step(&mut self, delta: f32, pixels: bool, now: Instant) -> Option<bool> {
        if !delta.is_finite() || delta == 0. {
            return None;
        }
        if !pixels {
            *self = Self::default();
            return Some(delta < 0.);
        }
        if self
            .last
            .is_none_or(|t| now.saturating_duration_since(t).as_millis() > 190)
        {
            self.consumed = false;
            self.drift = 0.;
        }
        self.last = Some(now);
        if self.consumed {
            return None;
        }
        self.drift += delta;
        if self.drift.abs() < 32. {
            return None;
        }
        self.consumed = true;
        Some(self.drift < 0.)
    }
}
#[cfg(test)]
mod workspace_scroll {
    use super::*;
    #[test]
    fn one_workspace_per_continuous_swipe() {
        let mut input = SpaceGesture::default();
        let t = Instant::now();
        assert_eq!(input.step(-19., true, t), None);
        assert_eq!(input.step(-23., true, t), Some(true));
        assert_eq!(input.step(-65., true, t), None);
        assert_eq!(
            input.step(50., true, t + std::time::Duration::from_millis(210)),
            Some(false)
        );
        assert_eq!(input.step(-30., false, t), Some(true));
    }
}
