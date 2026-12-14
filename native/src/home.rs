//! The clock, search, cards and footer share a measured vertical budget. On
//! short screens only the directory scrolls; the footer owns the final band.
use crate::{
    geometry::{Rect, rect},
    navigation::Category,
    paint::*,
    prefs::{Layout, Prefs},
    snow::Snow,
    ui::{Field, Intent, Plane, Sheet},
};
use gpui::TextAlign::{Center, Left};
use time::OffsetDateTime;
mod motion;

#[derive(Default)]
pub struct Home {
    pub undo: Vec<crate::directory::History>,
    pub scroll: f32,
    pub max_scroll: f32,
    pub snow: Snow,
    motion: motion::Motion,
    pub pointer_area: Option<Rect>,
    mouse: (f32, f32),
    pub focus: bool,
    pub editing: bool,
    pub scroll_view: Rect,
    pub orb: Rect,
    pub selected: Option<(usize, usize)>,
}
struct Plan {
    clock: Rect,
    date: Rect,
    orb: Rect,
    search: Rect,
    view: Rect,
    footer: Rect,
    columns: usize,
    padding: f32,
    cards: Vec<(Rect, usize)>,
    max: f32,
    rows: Vec<(f32, f32)>,
}
fn measure(
    area: Rect,
    layout: &Layout,
    categories: &[Category],
    lumen: bool,
    focus: bool,
    scroll: f32,
) -> Plan {
    let short = area.h < 636.;
    let stage = area.mid(
        (area.w - 2. * if area.w < 800. { 12. } else { 20. })
            .clamp(160., if lumen { 1590. } else { 1770. }),
        area.h,
    );
    let columns = if stage.w >= 982. {
        3
    } else if stage.w >= 636. {
        2
    } else {
        1
    };
    // Leave the 11px maximum snowbank and a little air below the last baseline.
    let footer_h = if stage.w < 487. {
        85.
    } else if stage.w < 790. {
        65.
    } else {
        38.
    };
    let footer_h = if lumen && stage.w >= 790. {
        (area.h * 0.055).clamp(39., 60.)
    } else {
        footer_h
    };
    let footer = if lumen && stage.w >= 790. {
        area.inset(30., 0.).last(footer_h)
    } else {
        stage.last(footer_h)
    };
    let free = stage.h - footer_h;
    let compact = short || columns < 3;
    // The published layout has a 112px clock, 36px gap, 70px search
    // row, 48px gutter and two 309px rows. Fit shorter browser views
    // while keeping the footer and all six cards visible on desktop.
    let fit = ((area.h * 0.91 - footer_h) / 914.).clamp(0.48, 1.);
    let clock_h = if layout.show_clock {
        if lumen {
            (76. * fit).max(46.)
        } else {
            (free * 0.156).clamp(46., 116.)
        }
    } else {
        0.
    };
    let date_h = if layout.show_clock {
        if lumen {
            (36. * fit).max(22.)
        } else {
            (free * 0.051).clamp(22., 39.)
        }
    } else {
        0.
    };
    let search_h = if lumen {
        (70. * fit.sqrt()).max(44.)
    } else {
        (free * 0.102).clamp(44., 72.)
    };
    let top = if lumen {
        area.h * 0.09 * fit * fit
    } else {
        (free * 0.030).clamp(8., 42.)
    };
    let gap = if lumen {
        (stage.w * 0.023).clamp(12., 30.)
    } else {
        0.
    };
    let air = if lumen {
        36. * fit
    } else {
        (free * 0.032).clamp(6., 25.)
    };
    let block = clock_h + date_h + air + search_h;
    let block_y = if focus || !layout.show_links {
        (free - block) * 0.44
    } else {
        top
    };
    let mut clock = stage.pos(0., block_y, stage.w, clock_h);
    let mut date = clock.pos(0., clock_h, stage.w, date_h);
    let width = stage.w.min(if lumen {
        832.
    } else if compact {
        670.
    } else {
        844.
    });
    let mut row = stage.pos(
        (stage.w - width) / 2.,
        block_y + block - search_h,
        width,
        search_h,
    );
    if layout.home_left {
        let x = stage.x + (stage.w * 0.036).min(24.);
        clock = rect(x, clock.y, clock.w - 30., clock.h);
        date = rect(x, date.y, date.w - 30., date.h);
        row.x = x;
        row.w = row.w.min(stage.right() - x)
    }
    let orb = if lumen {
        row.left(search_h - 2.).inset(0., 1.)
    } else {
        row.left(search_h)
    };
    let search = row.skip(
        search_h
            + if lumen {
                14.
            } else if compact {
                9.
            } else {
                15.
            },
    );
    let mut view = rect(
        stage.x,
        row.bottom()
            + if lumen {
                48. * fit
            } else {
                (free * if short { 0.038 } else { 0.054 }).clamp(10., 48.)
            },
        stage.w,
        0.,
    );
    view.h = (footer.y - view.y - 5.).max(0.);
    let rows_n = categories.len().div_ceil(columns);
    let row_gap = if lumen { (30. * fit).max(12.) } else { 0. };
    let padding = if lumen {
        (stage.w * 0.017).clamp(14., 31.)
    } else {
        (stage.w * 0.0155).clamp(13., 24.)
    };
    let w = (view.w - (columns - 1) as f32 * gap) / columns as f32;
    let mut target_h = if rows_n == 1 {
        view.h.min(345.)
    } else {
        ((view.h - row_gap) / 2.).min(355.)
    };
    target_h = if lumen {
        target_h.clamp(144., 309.)
    } else {
        target_h.max(if compact { 144. } else { 158. })
    };
    let mut rows = Vec::new();
    let mut cards = Vec::new();
    let mut y = view.y;
    for (i, groups) in categories.chunks(columns).enumerate() {
        let n = groups
            .iter()
            .map(|g| g.links.len().max(1).div_ceil(3))
            .max()
            .unwrap_or(3)
            .max(3);
        let h = target_h + ((n - 3) as f32 * (target_h * 0.207));
        rows.push((y, h));
        for j in 0..groups.len() {
            let x = view.x + j as f32 * (w + gap);
            cards.push((rect(x, y, w, h), i * columns + j))
        }
        y += h + row_gap;
    }
    let max = (y - row_gap - view.bottom()).max(0.);
    let offset = scroll.clamp(0., max);
    let center_extra = if !lumen && rows_n >= 2 {
        ((view.bottom() - (y - row_gap)) * 0.34).max(0.)
    } else {
        0.
    };
    for (r, _) in &mut cards {
        r.y += center_extra - offset
    }
    for (y, _) in &mut rows {
        *y += center_extra - offset
    }
    Plan {
        clock,
        date,
        orb,
        search,
        view,
        footer,
        columns,
        padding,
        cards,
        max,
        rows,
    }
}

/// Avoid treating every Latin glyph as a full-width ideograph. Real GPUI
/// shaping and ellipsis remain authoritative for unusual fonts and long links.
fn link_size(name: &str, width: f32, hh: f32, lumen: bool) -> f32 {
    let em = name
        .chars()
        .map(|c| match c {
            'i' | 'j' | 'l' | 'I' | ' ' | '.' | ',' | '\'' => 0.34,
            'M' | 'm' | 'W' | 'w' | '@' => 0.91,
            c if c.is_ascii() => 0.63,
            _ => 1.,
        })
        .sum::<f32>()
        .max(1.);
    let preferred = if lumen {
        (hh * 0.455).clamp(14., 19.5)
    } else {
        (hh * 0.39).clamp(13., 17.)
    };
    preferred.min((width - 10.) / em).max(12.)
}
fn glass(
    d: &mut Drawing,
    bg: &Wallpaper,
    cover: Rect,
    r: Rect,
    rad: f32,
    p: Palette,
    settings: &crate::theme::Look,
    search: bool,
    hover: f32,
) {
    if p.lumen && !p.strong && !settings.solid {
        let (fill, line) = if search {
            (0.13 + 0.05 * hover, 0.18 + 0.17 * hover)
        } else {
            (0.08 + 0.05 * hover, 0.12 + 0.08 * hover)
        };
        if search {
            d.shade(r, rad, 0x0000001a, 24., 4.);
            if hover > 0. {
                d.shade(r, rad, opacity(WHITE, (31. * hover) as u8), 40., 0.);
            }
        } else if hover > 0. {
            d.shade(r, rad, opacity(BLACK, (38. * hover) as u8), 48., 12.);
        }
        d.photo(
            r,
            rad,
            cover,
            if search { &bg.glass22 } else { &bg.glass16 },
        );
        let a = (fill * 255. * settings.glass as f32 / 100.).clamp(0., 255.) as u8;
        d.edge(
            r,
            rad,
            opacity(WHITE, a),
            opacity(WHITE, (line * 255.) as u8),
            1.,
        );
        return;
    }
    let sample = bg.sample(r, cover);
    let light = luminance(sample);
    let a = if p.strong || settings.solid {
        255
    } else {
        let amount = if p.lumen {
            if search { 61. } else { 30. }
        } else {
            if search { 105. } else { 72. }
        };
        ((amount + light * 113.) * settings.glass as f32 / 100.).clamp(25., 205.) as u8
    };
    let blue = if p.dark { 0x193049ff } else { 0x243f59ff };
    let material = mix(blue, sample, 0.10);
    let base = if settings.solid || p.strong {
        if p.dark { 0x1b3049ff } else { 0x29415aff }
    } else {
        material
    };
    d.shade(
        r,
        (rad - 0.8).max(0.),
        0x02132631,
        if p.lumen { 15. } else { 12. },
        5.,
    );
    if a != 255 {
        d.photo(r, rad, cover, &bg.frost)
    }
    d.sheen(
        r,
        rad,
        opacity(
            mix(
                base,
                WHITE,
                if a == 255 {
                    0.024
                } else if p.lumen {
                    0.156
                } else {
                    0.085
                },
            ),
            a,
        ),
        opacity(base, a.saturating_add(10)),
        165.,
        opacity(WHITE, if p.strong { 180 } else { 62 }),
    );
    if p.lumen {
        d.sheen(
            r.pad(1.4),
            rad - 1.4,
            0xffffff0a,
            0xd5edff03,
            152.,
            0xf8fcff12,
        );
        d.box_(r.top(1.25).inset(rad, 0.), 0.6, 0xf5ffff34);
    }
}
fn embossed(
    d: &mut Drawing,
    r: Rect,
    s: &str,
    font: &'static str,
    pt: f32,
    weight: f32,
    c: Ink,
    align: gpui::TextAlign,
) {
    d.word(r.moved(0., 0.85), s, font, pt, weight, 0x0719296e, align);
    d.word(r, s, font, pt, weight, c, align)
}
fn clock(d: &mut Drawing, r: &Plan, p: Palette, layout: &Layout) {
    if !layout.show_clock {
        return;
    }
    let t = OffsetDateTime::now_local()
        .unwrap_or_else(|_| OffsetDateTime::now_utc().to_offset(time::macros::offset!(+8)));
    let clock = r.clock;
    let align = if layout.home_left { Left } else { Center };
    let date = format!(
        "{}年{}月{}日  星期{}",
        t.year(),
        t.month() as u8,
        t.day(),
        ["一", "二", "三", "四", "五", "六", "日"][t.weekday().number_days_from_monday() as usize]
    );
    let size = (clock.h * if p.lumen { 1. } else { 0.81 }).min(clock.w * 0.197);
    if p.lumen {
        let label = format!("{:02}:{:02}:{:02}", t.hour(), t.minute(), t.second());
        d.word(
            clock.moved(0., 3.),
            &label,
            LATIN,
            size,
            800.,
            0x00000023,
            align,
        );
        d.word(clock, &label, LATIN, size, 800., WHITE, align)
    } else {
        let w = size * 3.30;
        let row = if layout.home_left {
            clock.left(w)
        } else {
            clock.mid(w, clock.h)
        };
        let hm = format!("{:02}:{:02}", t.hour(), t.minute());
        embossed(
            d,
            row.left(size * 2.53),
            &hm,
            "Segoe UI Light",
            size,
            300.,
            WHITE,
            Center,
        );
        let sec = row.tail(size * 0.67);
        d.box_(sec.left(1.).inset(0., size * 0.32), 0., 0xffffff92);
        embossed(
            d,
            sec.skip(size * 0.05),
            &format!("{:02}", t.second()),
            LATIN,
            size * 0.39,
            400.,
            WHITE,
            Center,
        );
        d.box_(
            row.last(1.).left(row.w * (t.second() as f32 + 1.) / 60.),
            0.5,
            0xffffff9a,
        )
    }
    embossed(
        d,
        r.date,
        &date,
        p.family,
        if p.lumen {
            (r.date.h * 0.56).clamp(14., 20.)
        } else {
            (r.date.h * 0.65).clamp(13., 22.)
        },
        if p.lumen { 500. } else { 400. },
        0xf9fcffff,
        align,
    );
}
fn footer(d: &mut Drawing, r: Rect, p: Palette, drift: f32) {
    {
        const LEFT: &str = "Tips：雪太多的时候点击Z清理雪吧";
        const CENTER: &str = "@Dzejy — 2026 — Zhi导航";
        const RIGHT: &str = "孤舟蓑笠翁，独钓寒江雪。";
        let r = r.cut(if r.w < 487. {
            13.
        } else if r.w < 790. {
            10.
        } else {
            7.
        });
        let pt = (r.w * 0.011).clamp(11.5, if p.lumen { 13. } else { 15. });
        let text = |d: &mut Drawing, a: Rect, s: &str, align| {
            let poem = s == RIGHT && p.lumen;
            let face = if poem { "KaiTi" } else { p.family };
            embossed(
                d,
                a,
                s,
                face,
                if poem { pt * 1.09 } else { pt },
                400.,
                if p.lumen && !p.strong {
                    0xffffff80
                } else {
                    WHITE
                },
                align,
            )
        };
        if r.w >= 790. {
            text(d, r.left(r.w * 0.348), LEFT, Left);
            text(d, r.mid(r.w * 0.302, r.h).moved(0., drift), CENTER, Center);
            text(d, r.tail(r.w * 0.342), RIGHT, gpui::TextAlign::Right);
        } else if r.w >= 487. {
            text(d, r.top(28.).left(r.w * 0.55), LEFT, Left);
            text(
                d,
                r.top(28.).tail(r.w * 0.45),
                RIGHT,
                gpui::TextAlign::Right,
            );
            text(d, r.last(27.), CENTER, Center)
        } else {
            text(d, r.top(24.), LEFT, Center);
            text(d, r.below(24.).top(24.), CENTER, Center);
            text(d, r.last(24.), RIGHT, Center)
        }
    }
}
impl Home {
    pub fn animating(&self, live: bool) -> bool {
        self.motion.changing() || (live && self.motion.live)
    }
    pub fn pointer(&mut self, point: (f32, f32), click: bool) {
        self.mouse = point;
        if self
            .pointer_area
            .is_some_and(|r| r.contains(point.0, point.1))
        {
            if click {
                self.snow.click(point.0, point.1);
            } else {
                self.snow.trail(point.0, point.1);
            }
        }
    }
    pub fn draw(
        &mut self,
        id: u64,
        l: &mut Plane,
        area: Rect,
        backdrop: Rect,
        p: Palette,
        settings: &crate::theme::Look,
        prefs: &Prefs,
        engine: &str,
        layout: &Layout,
        bg: &Wallpaper,
        focused: bool,
    ) {
        if area.w < 170. || area.h < 80. {
            return;
        }
        let mut plan = measure(
            area,
            layout,
            &prefs.categories,
            p.lumen,
            self.focus && !p.lumen,
            self.scroll,
        );
        self.motion.layout(
            id,
            area,
            &mut plan,
            p,
            self.focus,
            focused,
            l.hot(&Intent::ToggleHome),
            self.mouse,
            layout.home_left,
        );
        if !p.reduced && settings.snow > 0 && !settings.paused {
            self.pointer_area = Some(area);
        }
        let visible = self.motion.fade();
        self.max_scroll = plan.max;
        self.scroll = self.scroll.clamp(0., self.max_scroll);
        self.scroll_view = plan.view;
        self.orb = plan.orb;
        let cover = bg.cover(if p.lumen { area } else { backdrop });
        let cover = cover.mid(cover.w * self.motion.zoom, cover.h * self.motion.zoom);
        let old = l.art.mask(Some(backdrop));
        l.art.photo(backdrop, 0., cover, &bg.photo);
        if p.lumen {
            l.art.box_(backdrop, 0., 0x0000002e);
        } else {
            l.art.sheen(
                backdrop,
                0.,
                if p.dark { 0x06243d25 } else { 0x1e426410 },
                0x03152860,
                175.,
                CLEAR,
            );
        }
        let mut rails = vec![plan.search.top(1.)];
        if layout.show_links && !self.focus {
            for (card, _) in &plan.cards {
                if card.y >= plan.view.y - 8. && card.y < plan.view.bottom() {
                    rails.push(card.top(1.));
                }
            }
        }
        self.snow
            .draw(&mut l.art, false, self.focus, settings.snow > 0);
        l.art.fade(if p.lumen { visible } else { 1. });
        if layout.show_clock && (!p.lumen || p.strong) {
            let h = plan.clock.h + plan.date.h;
            let w = (plan.clock.h * 7.9).max(plan.date.h * 18.);
            let mut halo = rect(
                plan.clock.cx() - w * 0.5,
                plan.clock.y - h * 0.47,
                w,
                h * 2.,
            );
            if layout.home_left {
                halo.x = plan.clock.x - w * 0.27
            }
            l.art.photo(halo, 0., halo, &bg.veil)
        }
        clock(&mut l.art, &plan, p, layout);
        l.art.fade(1.);
        let z = plan.orb;
        let factor = if self.motion.live {
            1. + 0.05 * self.motion.orb()
        } else {
            1.
        };
        let orb = z.mid(z.w * factor, z.h * factor);
        let hot = l.hot(&Intent::ToggleHome);
        let pressed = l.down(&Intent::ToggleHome);
        let radius = if p.lumen { orb.h / 2. } else { orb.h * 0.31 };
        let orb_r = if pressed && !p.reduced {
            orb.pad(2.)
        } else {
            orb
        };
        glass(
            &mut l.art,
            bg,
            cover,
            orb_r,
            radius,
            p,
            settings,
            true,
            self.motion.orb(),
        );
        if !p.lumen && (hot || self.focus) {
            l.art.edge(orb_r, radius, 0xffffff19, 0xf5ffffff, 1.3)
        }
        embossed(
            &mut l.art,
            orb_r,
            "Z",
            LATIN,
            orb.h * 0.49,
            if p.lumen { 800. } else { 440. },
            WHITE,
            Center,
        );
        l.hit(
            orb,
            Intent::ToggleHome,
            if self.focus {
                "清雪并退出专注"
            } else {
                "清雪并专注"
            },
        );
        let search = plan.search;
        let radius = if p.lumen { search.h / 2. } else { radius };
        glass(
            &mut l.art,
            bg,
            cover,
            search,
            radius,
            p,
            settings,
            true,
            self.motion.search(),
        );
        if focused && (!p.lumen || p.strong) {
            l.art.edge(search, radius, CLEAR, WHITE, 1.7)
        }
        let lens = search
            .tail(search.h)
            .pad(if p.lumen { search.h * 9. / 70. } else { 6. });
        let find = Intent::Submit(Field::Home);
        let go = if l.hot(&find) { 0xffffff47 } else { 0xffffff1f };
        if p.lumen {
            l.art.edge(lens, lens.h / 2., go, 0xffffff1a, 0.8)
        } else {
            l.art.box_(lens.left(1.).inset(0., 6.), 0., 0xffffff55)
        }
        l.art.magnifier(lens, WHITE);
        l.hit(lens, find, "搜索");
        let engine_width = if p.lumen {
            (search.h * 1.4).min(search.w * 0.35).max(58.)
        } else {
            (search.w * 0.159).clamp(70., 109.)
        };
        let menu = search
            .trim(search.h + 3.)
            .tail(engine_width)
            .inset(0., search.h * 0.19);
        let engines = Intent::Show(Sheet::Engine);
        let active = l.hot(&engines);
        l.art.box_(
            menu,
            if p.lumen { menu.h / 2. } else { 5. },
            if active { 0xffffff33 } else { 0xffffff1f },
        );
        l.art.middle(
            menu.trim(15.),
            engine,
            if p.lumen {
                (search.h * 18. / 70.).clamp(12., 36.)
            } else {
                (search.h * 0.245).clamp(12., 17.)
            },
            550.,
            WHITE,
        );
        l.art.icon(menu.tail(22.).moved(-3., 0.), "▾", 13., WHITE);
        l.hit(menu, engines, "更换首页搜索引擎");
        let entry = search.inset(search.h * 0.36, 5.);
        l.padded_field(
            search.left(menu.x - search.x),
            entry.left(menu.x - entry.x - 6.),
            Field::Home,
            if p.lumen {
                (search.h * 0.30).clamp(14.5, 42.)
            } else {
                (search.h * 0.312).clamp(14.5, 21.)
            },
            WHITE,
        );
        let settings_r = area.inset(17., 15.).top(42.).tail(42.);
        let id = Intent::Show(Sheet::Home);
        let sr = if p.lumen { 21. } else { 9. };
        l.art.edge(
            settings_r,
            sr,
            if l.hot(&id) { 0xffffff38 } else { 0xffffff1f },
            0xffffff44,
            1.,
        );
        l.art.icon(settings_r, "⚙", 21., WHITE);
        l.hit(settings_r, id, "新标签页设置");
        if self.editing {
            let done = settings_r.below(0.).moved(-74., 0.);
            let done = rect(done.x, done.y, 68., done.h);
            l.art.edge(done, sr, 0x183b59ff, 0xffffff8a, 1.);
            l.art.middle(done, "完成", 14., 620., WHITE);
            l.hit(
                done,
                Intent::Directory(crate::directory::Op::Edit),
                "退出直接整理",
            )
        }
        if visible > 0. && layout.show_links {
            let first = l.hits.len();
            self.directory(l, &plan, p, prefs, settings, bg, cover, &mut rails);
            l.art.fade(1.);
            if self.focus {
                l.hits.truncate(first);
            }
        }
        rails.push(rect(area.x, area.bottom() - 60., area.w, 1.));
        self.snow.update(area, &rails, settings, self.focus);
        l.art.mask(Some(area));
        // The footer is never allowed to overlap cards. Bright wallpapers
        // receive a local falloff limited to the footer, preserving highlights
        // in the landscape and avoiding a solid full-width slab.
        if !p.lumen || p.strong {
            let bright = luminance(bg.sample(plan.footer, cover)) > 0.26;
            l.art.sheen(
                area.last(plan.footer.h + 22.),
                0.,
                0x0b253000,
                if bright { 0x071b2dad } else { 0x071b2d91 },
                180.,
                CLEAR,
            );
            if bright || plan.footer.w < 790. {
                let f = plan.footer;
                for x in [f.x + f.w * 0.13, f.cx(), f.right() - f.w * 0.13] {
                    let halo = rect(x - f.w * 0.29, f.cy() - f.h * 1.42, f.w * 0.58, f.h * 2.84);
                    l.art.photo(halo, 0., halo, &bg.veil)
                }
            }
        }
        footer(&mut l.art, plan.footer, p, self.motion.footer);
        self.snow
            .draw(&mut l.art, true, self.focus, settings.snow > 0);
        l.art.mask(old);
    }

    fn directory(
        &mut self,
        l: &mut Plane,
        m: &Plan,
        p: Palette,
        prefs: &Prefs,
        settings: &crate::theme::Look,
        bg: &Wallpaper,
        cover: Rect,
        rails: &mut Vec<Rect>,
    ) {
        let view = m.view;
        if !view.visible() {
            return;
        }
        let clip = rect(view.x - 10., view.y - 12., view.w + 20., view.h + 18.);
        let old = l.art.mask(Some(clip));
        if !p.lumen {
            let plate = if m.rows.len() == 1 {
                view.top(m.rows[0].1)
            } else {
                view
            };
            glass(&mut l.art, bg, cover, plate, 15., p, settings, false, 0.);
            for col in 1..m.columns {
                let x = plate.x + plate.w / m.columns as f32 * col as f32;
                l.art
                    .box_(rect(x, plate.y + 14., 1., plate.h - 28.), 0., 0xffffff50)
            }
            for &(y, _) in m.rows.iter().skip(1) {
                l.art
                    .box_(rect(plate.x + 14., y, plate.w - 28., 1.), 0., 0xffffff48)
            }
        }
        let mut ordinal = 0;
        for &(r, i) in &m.cards {
            if !r.intersect(view).visible() {
                continue;
            }
            let g = &prefs.categories[i];
            let n = g.links.len().max(1).div_ceil(3).max(3);
            let compact = r.h / (n as f32) < 69.;
            let pad = m.padding.min(r.h * 0.097).max(12.);
            let gap = if compact {
                5.
            } else {
                (r.h * 0.040).clamp(7., 13.)
            };
            let header = if compact {
                (r.h * 0.223).clamp(36., 46.)
            } else {
                (r.h * 0.238).clamp(45., 78.)
            };
            let hh = (r.h - header - gap * 1.45 - pad * 0.83 - gap * (n - 1) as f32) / n as f32;
            let title_bar = rect(
                r.x + pad,
                r.y + gap * 0.39,
                r.w - 2. * pad,
                header - gap * 0.35,
            );
            let link_w = (r.w - pad * 2. - gap * 2.) / 3.;
            let color = [
                0xff824bff, 0xff7c82ff, 0xffab3aff, 0x76e4e0ff, 0x9cb9ffff, 0xe6a6ffff,
            ][i % 6];
            let rad = if compact { 18. } else { 24. };
            if p.lumen {
                l.art.fade(self.motion.arrival(i) * self.motion.fade());
                glass(
                    &mut l.art,
                    bg,
                    cover,
                    r,
                    rad,
                    p,
                    settings,
                    false,
                    self.motion.hover(i),
                );
                let bar = title_bar.left(4.5).mid(4.5, (header * 0.414).min(26.));
                l.art.sheen(bar, 2.25, 0x8ab4f8ff, 0x669df6ff, 178., CLEAR);
                embossed(
                    &mut l.art,
                    title_bar.skip(16.),
                    &g.name,
                    p.family,
                    if compact {
                        (header * 0.47).clamp(17.5, 21.)
                    } else {
                        (header * 0.39).clamp(20., 23.)
                    },
                    600.,
                    if p.strong { WHITE } else { 0xffffffe6 },
                    Left,
                );
                l.art.box_(title_bar.last(1.), 0., 0xffffff14)
            } else {
                let logo = title_bar.left(28.).mid(27., 27.);
                l.art
                    .edge(logo, 7., opacity(color, 35), opacity(color, 145), 1.);
                l.art
                    .icon(logo, ["⌂", "♧", "♫", "✎", "◫", "◇"][i % 6], 16., WHITE);
                embossed(
                    &mut l.art,
                    title_bar.skip(36.).trim(42.),
                    &g.name,
                    p.family,
                    if compact { 15. } else { 18. },
                    550.,
                    WHITE,
                    Left,
                );
                l.art.word(
                    title_bar.tail(36.),
                    format!("{:02}", i + 1),
                    LATIN,
                    13.,
                    450.,
                    0xe0efffff,
                    gpui::TextAlign::Right,
                )
            }
            let title_hit = title_bar.intersect(view);
            if title_hit.h >= 24. {
                l.hit(title_hit, Intent::Group(i), format!("整理 · {}", g.name))
            }
            for (j, link) in g.links.iter().enumerate() {
                let (col, row) = (j % 3, j / 3);
                let button = rect(
                    title_bar.x + (link_w + gap) * col as f32,
                    r.y + header + gap * 1.45 + (hh + gap) * row as f32,
                    link_w,
                    hh,
                );
                let act = Intent::Quick(i, j);
                let hot = l.hot(&act);
                let down = l.down(&act);
                let selected = self.selected == Some((i, j));
                if !self.focus && button.y >= view.y && button.y < view.bottom() {
                    rails.push(button.top(1.));
                }
                let hover = self.motion.link(ordinal, hot);
                ordinal += 1;
                let face = if down && !p.reduced {
                    button.pad(1.5).moved(0., 1.)
                } else if !p.reduced && p.lumen {
                    button.moved(0., -1.5 * hover)
                } else {
                    button
                };
                if p.lumen {
                    let fill = if p.strong {
                        0x03132caa
                    } else if down {
                        0xffffff38
                    } else {
                        opacity(WHITE, (15. + 23. * hover) as u8)
                    };
                    let border = if selected {
                        0xffffffb0
                    } else {
                        opacity(WHITE, (15. + 23. * hover) as u8)
                    };
                    let radius = if compact { 10. } else { 15. };
                    if hover > 0. && !p.reduced {
                        l.art
                            .shade(face, radius, opacity(BLACK, (26. * hover) as u8), 18., 3.);
                    }
                    l.art.edge(face, radius, fill, border, 1.);
                } else {
                    if col > 0 {
                        l.art.box_(
                            button.left(1.).moved(-gap / 2., 0.).inset(0., hh * 0.22),
                            0.,
                            0xffffff2b,
                        )
                    }
                    if row > 0 {
                        l.art
                            .box_(button.top(0.75).moved(0., -gap / 2.), 0., 0xffffff2b)
                    }
                    if hot || selected {
                        l.art.edge(
                            face,
                            5.,
                            if down { 0x08182b72 } else { 0x19385650 },
                            0xffffff66,
                            1.,
                        );
                        l.art.box_(face.last(1.6).inset(8., 0.), 0.8, color)
                    }
                }
                let icon = prefs.icons.get(&link.url).filter(|v| !v.is_empty());
                let badge = if icon.is_some() {
                    (link_w * 0.22).clamp(15., 28.)
                } else {
                    0.
                };
                let pt = link_size(&link.name, link_w - badge, hh, p.lumen);
                if self.editing {
                    l.art.edge(face, 6., CLEAR, 0xeffffff0, 0.7);
                }
                let text = if let Some(icon) = icon {
                    let width = badge;
                    l.art.middle(
                        face.left(width).moved(3., 0.),
                        icon,
                        pt.min(width - 2.),
                        500.,
                        WHITE,
                    );
                    face.skip(width + 4.).trim(3.)
                } else {
                    face.inset(4., 0.)
                };
                embossed(
                    &mut l.art,
                    text,
                    &link.name,
                    p.family,
                    pt,
                    if p.lumen { 400. } else { 415. },
                    if p.lumen && !p.strong {
                        opacity(WHITE, (204. + 51. * hover) as u8)
                    } else {
                        WHITE
                    },
                    Center,
                );
                let hit = button.intersect(view);
                if hit.h >= 24. {
                    l.hit(hit, act, format!("{} · {}", link.name, link.url))
                }
            }
            if g.links.is_empty() {
                let add = r.inset(pad, 0.).below(header + gap * 1.45).top(hh);
                l.art.middle(add, "＋ 添加链接", 14., 500., WHITE);
                let hit = add.intersect(view);
                if hit.h >= 24. {
                    l.hit(hit, Intent::Show(Sheet::Link(i, usize::MAX)), "添加链接")
                }
            }
        }
        l.art.fade(1.);
        if m.cards.is_empty() {
            let add = view.mid(view.w.min(230.), 50.);
            l.key(
                p,
                add,
                Intent::Show(Sheet::Group(usize::MAX)),
                "＋ 新建导航分类",
                true,
            )
        }
        if m.max > 0.1 {
            let height = (view.h * view.h / (view.h + m.max)).max(25.).min(view.h);
            let track = view.tail(3.).moved(6., 0.);
            let y = (view.h - height) * self.scroll / m.max;
            l.art.box_(track, 1.5, 0x12334a4d);
            l.art.box_(track.below(y).top(height), 1.5, 0xffffffb0)
        }
        l.art.mask(old);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn english_names_and_short_labels_keep_their_weight() {
        for text in ["DeepSeek", "Bookmate", "GitHub", "文件压缩"] {
            assert!(link_size(text, 112., 41., true) >= 18.5);
        }
        assert!(link_size("个人定制的较长名称", 76., 35., true) >= 12.);
    }
    #[test]
    fn footer_and_actions_have_space() {
        let p = Prefs::default();
        for w in [
            368., 414., 480., 520., 768., 1024., 1280., 1366., 1440., 1920., 2560.,
        ] {
            for h in [430., 586., 660., 720., 780., 900., 1080., 1390.] {
                for lum in [true, false] {
                    let m = measure(
                        rect(0., 138., w, h - 138.),
                        p.layout(),
                        &p.categories,
                        lum,
                        false,
                        0.,
                    );
                    assert!(m.view.bottom() <= m.footer.y + 0.1);
                    assert!(m.orb.bottom() <= m.view.y);
                    assert!(m.date.bottom() < m.orb.y);
                    if w >= 1024. && h >= 720. {
                        assert_eq!(m.columns, 3);
                        assert_eq!(m.cards.len(), 6);
                        assert!(m.max < 0.1, "{w}/{h} overflow {}", m.max);
                        for (card, _) in &m.cards {
                            assert!(card.fits(m.view));
                            assert!(!card.intersect(m.footer).visible());
                        }
                    }
                }
            }
        }
    }
}
