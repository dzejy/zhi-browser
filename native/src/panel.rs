//! Anchored and docked surfaces use the same content, commands and edit entities.
use crate::rich_text::Mode as TextMode;
use crate::{
    geometry::{Rect, rect},
    paint::*,
    prefs::{Side, Tool},
    ui::{Field, Intent, Layer, Plane, Sheet},
};
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    Normal,
    Subtle,
    Accent,
    Good,
    Warn,
    Bad,
}
impl Tone {
    pub fn ink(self, p: Palette) -> Ink {
        match self {
            Self::Normal => p.text,
            Self::Subtle => p.muted,
            Self::Accent => p.accent,
            Self::Good => p.good,
            Self::Warn => p.warn,
            Self::Bad => p.bad,
        }
    }
}
pub enum Row {
    Transfer(crate::transfer::Summary),
    Image(std::sync::Arc<gpui::RenderImage>, f32, f32),
    Label(String, Tone),
    Section(String),
    Input(Field),
    Divider,
    Button(String, String, String, Intent, Tone, bool),
    Keys(Vec<(String, Intent, bool)>),
    Dots(Vec<(String, Ink, Intent, bool)>),
    Text(String, Tone),
    Article(String, TextMode),
    Run(usize, f32),
    Progress(f32, Tone),
    Space(f32),
    Node {
        title: String,
        note: String,
        picked: bool,
        favorite: bool,
        choose: Intent,
        toggle: Intent,
        inspect: Intent,
    },
}
#[derive(Default)]
pub struct Panel {
    min_height: f32,
    pub feedback: Option<String>,
    pub title: String,
    pub badge: String,
    pub rows: Vec<Row>,
    pub primary: Option<Intent>,
    pub first: Option<Field>,
}
impl Panel {
    // Async previews can reserve space before their rows arrive. This never
    // changes scroll range and still respects the active monitor's bounds.
    pub fn reserve_height(&mut self, px: f32) {
        if px.is_finite() {
            self.min_height = self.min_height.max(px.clamp(0., 748.))
        }
    }
    pub fn named(s: impl Into<String>) -> Self {
        Self {
            title: s.into(),
            ..Self::default()
        }
    }
    pub fn image(&mut self, image: std::sync::Arc<gpui::RenderImage>, aspect: f32, max_h: f32) {
        self.rows.push(Row::Image(
            image,
            aspect.clamp(0.03, 33.),
            max_h.clamp(40., 480.),
        ))
    }
    pub fn label(&mut self, s: impl Into<String>) {
        self.rows.push(Row::Label(s.into(), Tone::Subtle))
    }
    pub fn section(&mut self, s: impl Into<String>) {
        self.rows.push(Row::Section(s.into()))
    }
    pub fn status(&mut self, s: impl Into<String>, tone: Tone) {
        self.rows.push(Row::Label(s.into(), tone))
    }
    pub fn markdown(&mut self, s: impl Into<String>) {
        self.rows.push(Row::Article(s.into(), TextMode::Markdown))
    }
    pub fn reader(&mut self, s: impl Into<String>) {
        self.rows.push(Row::Article(s.into(), TextMode::Article))
    }
    pub fn table(&mut self, rows: &[Vec<String>]) {
        let data = rows
            .iter()
            .map(|r| {
                r.iter()
                    .map(|v| v.replace(['\n', '\r', '\t'], " "))
                    .collect::<Vec<_>>()
                    .join("\t")
            })
            .collect::<Vec<_>>()
            .join("\n");
        self.rows.push(Row::Article(data, TextMode::Table))
    }
    pub fn paragraph(&mut self, s: impl Into<String>) {
        self.rows.push(Row::Text(s.into(), Tone::Normal))
    }
    pub fn explain(&mut self, s: impl Into<String>, tone: Tone) {
        self.rows.push(Row::Text(s.into(), tone))
    }
    pub fn input(&mut self, f: Field) {
        self.first.get_or_insert(f);
        self.rows.push(Row::Input(f))
    }
    pub fn line(&mut self) {
        self.rows.push(Row::Divider)
    }
    pub fn key(&mut self, label: &str, id: Intent) {
        self.rows
            .push(Row::Keys(vec![(label.to_string(), id, false)]))
    }
    pub fn action(&mut self, label: &str, id: Intent) {
        self.primary = Some(id.clone());
        self.rows
            .push(Row::Keys(vec![(label.to_string(), id, true)]))
    }
    pub fn keys<const N: usize>(&mut self, v: [(&str, Intent, bool); N]) {
        self.rows.push(Row::Keys(
            v.into_iter()
                .map(|(s, i, k)| (s.to_owned(), i, k))
                .collect(),
        ))
    }
    pub fn chips(&mut self, entries: Vec<(String, Intent, bool)>, count: usize) {
        for chunk in entries.chunks(count.max(1)) {
            self.rows.push(Row::Keys(chunk.to_vec()))
        }
    }
    pub fn button(
        &mut self,
        icon: &str,
        text: impl Into<String>,
        hint: impl Into<String>,
        id: Intent,
    ) {
        self.rows.push(Row::Button(
            icon.to_string(),
            text.into(),
            hint.into(),
            id,
            Tone::Normal,
            false,
        ))
    }
    pub fn toggle(&mut self, text: &str, on: bool, id: Intent) {
        self.rows.push(Row::Button(
            if on { "✓" } else { "·" }.into(),
            text.into(),
            if on { "开" } else { "关" }.into(),
            id,
            Tone::Normal,
            on,
        ))
    }
    pub fn tool(&mut self, t: Tool) {
        self.button(t.icon(), t.label(), t.shortcut(), Intent::Tool(t))
    }
    pub fn danger(&mut self, text: &str, id: Intent) {
        self.rows.push(Row::Button(
            "!".into(),
            text.into(),
            "".into(),
            id,
            Tone::Bad,
            false,
        ))
    }
    pub fn palette(&mut self, dots: Vec<(String, Ink, Intent, bool)>) {
        self.rows.push(Row::Dots(dots))
    }
    pub fn progress(&mut self, v: f32, t: Tone) {
        self.rows.push(Row::Progress(v, t))
    }
}
fn height(row: &Row) -> f32 {
    match row {
        Row::Transfer(v) => v.height(),
        Row::Space(h) => *h,
        Row::Node { .. } => 42.,
        Row::Image(_, _, h) => *h + 10.,
        Row::Section(_) => 32.,
        Row::Label(..) => 27.,
        Row::Input(field) => field.input_height(),
        Row::Divider => 13.,
        Row::Button(..) => 39.,
        Row::Keys(_) => 42.,
        Row::Dots(_) => 40.,
        Row::Text(..) | Row::Article(..) => 23.,
        Row::Run(_, h) => *h,
        Row::Progress(..) => 12.,
    }
}
pub fn can_dock(what: &Sheet) -> bool {
    matches!(
        what,
        Sheet::Tool(
            Tool::Ai
                | Tool::Note
                | Tool::Tasks
                | Tool::Downloads
                | Tool::WebPanel
                | Tool::History
                | Tool::Library
                | Tool::Bookmarks
                | Tool::Proxy
                | Tool::Read
                | Tool::Agent
                | Tool::Sniff
                | Tool::Translate
                | Tool::Scripts
                | Tool::Settings
                | Tool::Performance
        )
    )
}
impl Panel {
    pub fn paint(
        self,
        l: &mut Plane,
        layer: &mut Layer,
        p: Palette,
        screen: Rect,
        anchor: Rect,
        dock: Option<Rect>,
        focused: Option<Field>,
        prefs: &crate::prefs::Prefs,
        w: &gpui::Window,
    ) {
        let width = dock.map_or(layer.what.width().min(screen.w - 12.), |a| a.w);
        let rows = layer.board.compose(self.rows, width, p, prefs, w);
        let content = rows.iter().map(height).sum::<f32>() + 9.;
        let header_h = 48.;
        let height_hint = (content + header_h + 12.)
            .max(self.min_height)
            .max(if self.feedback.is_some() { 155. } else { 0. });
        let panel = dock.unwrap_or_else(|| {
            anchor.floating(screen, width, height_hint.min(748.), layer.parent_row)
        });
        layer.bounds = panel;
        let radius = if dock.is_some() {
            0.
        } else if p.lumen {
            14.
        } else {
            9.
        };
        let tint = if p.dark { 0x00091570 } else { 0x03122836 };
        if dock.is_none() {
            l.art.shade(panel, radius, tint, 24., 8.)
        }
        l.art.edge(panel, radius, p.panel, p.line, 1.);
        if p.lumen {
            l.art.sheen(
                panel.pad(1.),
                (radius - 1.).max(0.),
                opacity(p.focus, 13),
                0x00000000,
                150.,
                opacity(WHITE, 12),
            );
            let rail = panel.top(2.).inset(radius + 6., 0.);
            l.art.sheen(
                rail,
                1.,
                opacity(p.focus, 193),
                opacity(p.focus, 0),
                90.,
                CLEAR,
            )
        }
        l.hit(panel, Intent::None, "");
        let head = panel.top(header_h).inset(11., 6.);
        let mut x = head.right();
        use crate::portals::{Op as Pane, Presentation as Mode, detachable, entry, manageable};
        let mut buttons = Vec::new();
        if layer.what.modal() {
            buttons.push(("×", Intent::Dismiss, "取消"))
        } else if layer.presentation == Mode::Child {
            if layer.parent_row {
                buttons.push(("×", Intent::Dismiss, "收起下一层"))
            }
        } else if layer.internal {
            buttons.push((
                "×",
                crate::center::entry(crate::center::Op::ClosePage),
                "收起管理页",
            ));
        } else if layer.presentation == Mode::Page {
            buttons.push(("×", Intent::Dismiss, "收起管理页"));
            buttons.push(("↙", entry(Pane::Back), "返回原面板"))
        } else {
            buttons.push(("×", Intent::Dismiss, "关闭面板"));
            if matches!(layer.presentation, Mode::Side | Mode::Held) {
                buttons.push((
                    "↙",
                    Intent::Undock,
                    if layer.presentation == Mode::Side {
                        "取消停靠"
                    } else {
                        "恢复临时展开"
                    },
                ))
            }
            if detachable(&layer.what) {
                buttons.push(("↗", Intent::Float, "移到独立窗口，也可拖动此按钮"))
            }
            if can_dock(&layer.what) && layer.presentation != Mode::Side {
                buttons.push(("◨", Intent::Dock(Side::Right), "停靠到右侧"));
                buttons.push(("◧", Intent::Dock(Side::Left), "停靠到左侧"));
                if layer.presentation == Mode::Near {
                    buttons.push(("⌖", entry(Pane::Hold), "钉住浮层，网页宽度不变"))
                }
            }
            if manageable(&layer.what) {
                buttons.push(("⛶", Intent::OpenAll, "打开完整管理页"))
            }
        }
        let step = if head.w < 370. && buttons.len() >= 4 {
            27.
        } else {
            31.
        };
        for (glyph, id, hint) in buttons {
            x -= step;
            let a = rect(x, head.y, step - 1., head.h);
            if l.hot(&id) {
                l.art.box_(a.inset(0., 2.), 6., p.raised)
            }
            l.art
                .icon(a, glyph, if glyph == "×" { 21. } else { 16. }, p.muted);
            l.hit(a, id, hint)
        }
        let back = if layer.parent_row && layer.presentation != Mode::Page {
            32.
        } else {
            0.
        };
        if back > 0. {
            let key = head.left(30.);
            l.art.icon(key, "‹", 22., p.text);
            l.hit(key, Intent::Back, "返回上层")
        }
        let a = head.skip(back + 5.).left((x - head.x - back - 8.).max(0.));
        let name = if self.title.is_empty() {
            layer.what.name()
        } else {
            self.title.as_str()
        };
        l.describe(a, name, gpui::Role::Heading);
        let badge = (self.badge.chars().count() as f32 * 13. + 10.).min(a.w * 0.45);
        l.art.left(
            a.trim(if self.badge.is_empty() { 0. } else { badge }),
            name,
            if p.lumen { 17. } else { 16. },
            if p.lumen { 700. } else { 560. },
            p.text,
        );
        l.art.right(a.tail(badge), self.badge, 12., 520., p.accent);
        l.art
            .box_(panel.top(header_h).last(1.).inset(12., 0.), 0., p.line);
        let mut body = panel.below(header_h + 5.).cut(7.).inset(11., 0.);
        // Reserve a real, non-interactive footer. Paint, UIA and physical
        // targets share the smaller viewport. Feedback never covers a button.
        if let Some(text) = self.feedback.filter(|s| !s.is_empty()) {
            let lines = crate::shell::problem::rows(&text, body.w - 25.);
            let n = lines.len().min(if body.h < 100. { 1 } else { 3 });
            let footer = body.last(15. + n as f32 * 18.);
            body = body.cut(footer.h + 4.);
            l.art.edge(footer, p.radius.min(8.), p.soft, p.outline, 1.);
            l.art.box_(footer.left(3.).inset(0., 7.), 1.5, p.accent);
            l.describe(footer, &text, gpui::Role::Status);
            for (i, line) in lines.iter().take(n).enumerate() {
                let row = footer.inset(11., 5.).below(i as f32 * 18.).top(21.);
                l.art.left(row, line, 12.5, 520., p.text)
            }
            l.hit(footer, Intent::None, "");
        }
        layer.cap = (content - body.h).max(0.);
        layer.scroll = layer.scroll.clamp(0., layer.cap);
        let mut y = body.y - layer.scroll;
        let prev = l.art.mask(Some(body));
        for row in rows {
            let h = height(&row);
            let r = rect(body.x, y, body.w, h);
            y += h;
            let clipped = r.intersect(body);
            if !clipped.visible() {
                continue;
            }
            // A scrolled action needs a full label and a usable target.
            // Keep the original row advance so dragging never moves neighbours.
            let r = match &row {
                Row::Button(..) | Row::Keys(..) | Row::Dots(..) => {
                    if clipped.h < 30. {
                        continue;
                    }
                    clipped
                }
                _ => r,
            };
            let inner = r.inset(4., 2.);
            let before = l.hits.len();
            match row {
                Row::Transfer(v) => v.paint(l, r, clipped, p),
                Row::Image(image, aspect, h) => {
                    let width = inner.w.min(h * aspect);
                    let box_ = r.mid(width, width / aspect);
                    l.art.photo(box_, p.radius * 0.7, box_, &image)
                }
                Row::Space(_) => {}
                Row::Node {
                    title,
                    note,
                    picked,
                    favorite,
                    choose,
                    toggle,
                    inspect,
                } => {
                    let pin = inner.left(32.);
                    let center = inner.skip(32.).trim(82.);
                    let trail = inner.tail(82.);
                    let hot = l.hot(&choose) || l.hot(&toggle) || l.hot(&inspect);
                    let ink = if picked { p.accent } else { p.text };
                    if hot || picked {
                        l.art.box_(
                            r.pad(1.),
                            if p.lumen { 9. } else { 3. },
                            if hot { p.raised } else { p.soft },
                        )
                    }
                    if picked {
                        l.art.box_(r.inset(0., 5.).left(3.), 1.5, p.accent)
                    }
                    l.art.icon(
                        pin,
                        if favorite { "★" } else { "☆" },
                        16.,
                        if l.hot(&toggle) || favorite {
                            p.accent
                        } else {
                            p.muted
                        },
                    );
                    l.art.left(
                        center.inset(3., 0.),
                        title.clone(),
                        13.5,
                        if picked { 640. } else { 480. },
                        ink,
                    );
                    l.art.right(
                        trail.trim(5.),
                        note,
                        12.,
                        490.,
                        if l.hot(&inspect) { p.accent } else { p.muted },
                    );
                    l.hit(center, choose, title);
                    l.hit(pin, toggle, "收藏此节点");
                    l.hit(trail, inspect, "节点详情与测速")
                }
                Row::Divider => l.art.box_(r.mid(r.w - 12., 1.), 0., p.line),
                Row::Section(s) => {
                    l.describe(clipped, &s, gpui::Role::Heading);
                    if p.lumen {
                        l.art.sheen(
                            inner.left(3.5).inset(0., 6.),
                            1.75,
                            0xff6844ff,
                            0xffce56ff,
                            180.,
                            CLEAR,
                        )
                    }
                    l.art.left(
                        inner.skip(if p.lumen { 11. } else { 3. }),
                        s,
                        13.,
                        640.,
                        if p.lumen { p.text } else { p.accent },
                    )
                }
                Row::Label(s, tone) => {
                    l.describe(clipped, &s, gpui::Role::Label);
                    l.art.left(inner.skip(4.), s, 12.7, 450., tone.ink(p))
                }
                Row::Text(..) | Row::Article(..) => unreachable!("prepared above"),
                Row::Run(index, _) => layer.board.draw(l, index, r, body, p),
                Row::Button(icon, name, hint, action, tone, on) => {
                    let hot = l.hot(&action);
                    let ink = if on { p.accent } else { tone.ink(p) };
                    if hot || on {
                        l.art.box_(
                            r.pad(1.),
                            p.radius * 0.68,
                            if hot { p.raised } else { p.soft },
                        )
                    }
                    if hot && p.lumen {
                        l.art.box_(r.left(2.6).inset(0., 6.), 1.3, p.focus)
                    }
                    if !icon.is_empty() {
                        l.art.icon(
                            inner.left(29.),
                            &icon,
                            16.,
                            if hot || on { p.accent } else { ink },
                        )
                    }
                    let note = if hint.is_empty() {
                        0.
                    } else {
                        let width = |s: &str, size: f32| {
                            s.chars()
                                .map(|ch| {
                                    if ch.is_ascii() {
                                        size * 0.62
                                    } else {
                                        size * 1.06
                                    }
                                })
                                .sum::<f32>()
                        };
                        let main = width(&name, 14.) + if icon.is_empty() { 19. } else { 49. };
                        let cap = (inner.w - main).max(inner.w * 0.41).min(inner.w * 0.66);
                        (width(&hint, 12.) + 14.).min(cap)
                    };
                    l.art.left(
                        inner
                            .skip(if icon.is_empty() { 6. } else { 35. })
                            .trim(note),
                        &name,
                        14.,
                        510.,
                        ink,
                    );
                    l.art.right(
                        inner.tail(note).trim(5.),
                        &hint,
                        12.,
                        450.,
                        if on { p.accent } else { p.muted },
                    );
                    l.hit(r, action, format!("{name}  {hint}"));
                }
                Row::Input(field) => {
                    let active = focused == Some(field);
                    let slot = r.pad(3.);
                    l.art.edge(
                        slot,
                        p.radius * 0.67,
                        if p.dark {
                            mix(p.base, BLACK, 0.16)
                        } else {
                            WHITE
                        },
                        if active { p.accent } else { p.outline },
                        if active { 1.6 } else { 1. },
                    );
                    let visible = slot.intersect(body);
                    if visible.h >= 30. {
                        l.field(
                            visible.inset(10., if field.multiline() { 5. } else { 3. }),
                            field,
                            14.,
                            p.text,
                        )
                    } else if visible.h > 2. {
                        l.hit(visible, Intent::Focus(field), field.hint())
                    }
                }
                Row::Keys(buttons) => {
                    let n = buttons.len().max(1) as f32;
                    for (j, (s, i, k)) in buttons.into_iter().enumerate() {
                        let a = r.skip(j as f32 * r.w / n).left(r.w / n).pad(3.);
                        l.key(p, a, i, &s, k)
                    }
                }
                Row::Dots(dots) => {
                    let n = dots.len().max(1) as f32;
                    for (j, (s, c, id, sel)) in dots.into_iter().enumerate() {
                        let a = r.skip(j as f32 * r.w / n).left(r.w / n);
                        let d = a.mid(a.w.min(28.) - 2., a.w.min(28.) - 2.);
                        let rad = if p.lumen { d.w / 2. } else { 5. };
                        l.art.edge(
                            d,
                            rad,
                            c,
                            if sel || l.hot(&id) { p.accent } else { p.line },
                            if sel { 2. } else { 1. },
                        );
                        if sel {
                            l.art.icon(d, "✓", 15., legible(WHITE, c, 4.5))
                        }
                        l.hit(a, id, s)
                    }
                }
                Row::Progress(k, tone) => {
                    l.bar(clipped, k);
                    let a = r.mid(r.w - 10., if p.lumen { 5. } else { 3. });
                    l.art.box_(a, 2., p.line);
                    let filled = a.left(a.w * k.clamp(0., 1.));
                    l.art.sheen(filled, 2., p.accent, tone.ink(p), 90., CLEAR);
                }
            }
            for h in &mut l.hits[before..] {
                h.r = h.r.intersect(body)
            }
        }
        l.art.mask(prev);
        if layer.cap > 0. {
            let rail = body.tail(3.).moved(6., 0.);
            let h = (body.h * body.h / content).max(26.).min(body.h);
            l.art.box_(rail, 1.5, p.line);
            l.art.box_(
                rail.below((body.h - h) * layer.scroll / layer.cap).top(h),
                1.5,
                p.muted,
            )
        }
    }
}
