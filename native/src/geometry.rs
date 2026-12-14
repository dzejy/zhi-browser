//! One layout in logical pixels for GPUI paint, hit testing, overlays and CEF.
use crate::{
    model::Id,
    prefs::{Layout, Side, Style, Tool},
};
use zhi_engine::Viewport;

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
pub fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect {
        x,
        y,
        w: w.max(0.),
        h: h.max(0.),
    }
}
impl Rect {
    pub fn right(self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(self) -> f32 {
        self.y + self.h
    }
    pub fn cx(self) -> f32 {
        self.x + self.w * 0.5
    }
    pub fn cy(self) -> f32 {
        self.y + self.h * 0.5
    }
    pub fn inset(self, dx: f32, dy: f32) -> Self {
        rect(self.x + dx, self.y + dy, self.w - 2. * dx, self.h - 2. * dy)
    }
    pub fn pad(self, a: f32) -> Self {
        self.inset(a, a)
    }
    pub fn moved(self, x: f32, y: f32) -> Self {
        rect(self.x + x, self.y + y, self.w, self.h)
    }
    pub fn pos(self, x: f32, y: f32, w: f32, h: f32) -> Self {
        rect(self.x + x, self.y + y, w, h)
    }
    pub fn left(self, w: f32) -> Self {
        rect(self.x, self.y, w.min(self.w), self.h)
    }
    pub fn tail(self, w: f32) -> Self {
        rect(self.right() - w.min(self.w), self.y, w.min(self.w), self.h)
    }
    pub fn mid(self, w: f32, h: f32) -> Self {
        rect(self.cx() - w / 2., self.cy() - h / 2., w, h)
    }
    pub fn top(self, h: f32) -> Self {
        rect(self.x, self.y, self.w, h.min(self.h))
    }
    pub fn last(self, h: f32) -> Self {
        rect(self.x, self.bottom() - h.min(self.h), self.w, h.min(self.h))
    }
    pub fn skip(self, w: f32) -> Self {
        rect(self.x + w, self.y, self.w - w, self.h)
    }
    pub fn below(self, h: f32) -> Self {
        rect(self.x, self.y + h, self.w, self.h - h)
    }
    pub fn trim(self, w: f32) -> Self {
        rect(self.x, self.y, self.w - w, self.h)
    }
    pub fn cut(self, h: f32) -> Self {
        rect(self.x, self.y, self.w, self.h - h)
    }
    pub fn contains(self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.right() && y < self.bottom()
    }
    pub fn intersect(self, b: Self) -> Self {
        let (x, y) = (self.x.max(b.x), self.y.max(b.y));
        rect(
            x,
            y,
            self.right().min(b.right()) - x,
            self.bottom().min(b.bottom()) - y,
        )
    }
    pub fn fits(self, b: Self) -> bool {
        self.x >= b.x - 0.01
            && self.y >= b.y - 0.01
            && self.right() <= b.right() + 0.01
            && self.bottom() <= b.bottom() + 0.01
    }
    pub fn visible(self) -> bool {
        self.w > 0. && self.h > 0.
    }
    pub fn viewport(self, parent: isize, dpi: f32) -> Viewport {
        let p = |v: f32| (v * dpi).round() as i32;
        Viewport {
            parent,
            x: p(self.x),
            y: p(self.y),
            width: p(self.right()) - p(self.x),
            height: p(self.bottom()) - p(self.y),
            visible: self.visible(),
        }
    }
    /// Keep the *outer* rounded rectangle, even when it begins above the
    /// web view. Clipping first would introduce two new corners inside it.
    pub fn hole(self, overlay: Self, dpi: f32, radius: f32) -> Option<[i32; 5]> {
        if !self.intersect(overlay).visible() {
            return None;
        }
        let (a, b) = (self.viewport(0, dpi), overlay.viewport(0, dpi));
        Some([
            b.x - a.x,
            b.y - a.y,
            b.width,
            b.height,
            (radius * dpi).round() as i32,
        ])
    }
    #[cfg(test)]
    pub fn clipping(self, overlay: Self, dpi: f32) -> [i32; 4] {
        let overlap = self.intersect(overlay);
        if !overlap.visible() {
            return [0; 4];
        }
        let (a, b) = (self.viewport(0, dpi), overlap.viewport(0, dpi));
        [b.x - a.x, b.y - a.y, b.width, b.height]
    }
    pub fn side(self, area: Self) -> Side {
        if self.cx() <= area.cx() {
            Side::Left
        } else {
            Side::Right
        }
    }
    pub fn floating(self, area: Self, w: f32, h: f32, from_side: bool) -> Self {
        let safe = area.pad(6.);
        let width = w.min(safe.w);
        let height = h.min(safe.h);
        let x = if self.side(area) == Side::Left {
            self.x
        } else {
            self.right() - width
        };
        let x = x.clamp(safe.x, (safe.right() - width).max(safe.x));
        let gap = 4.;
        let below = (safe.bottom() - self.bottom() - gap).max(0.);
        let above = (self.y - gap - safe.y).max(0.);
        if from_side {
            let left = self.x - width - gap;
            let right = self.right() + gap;
            if right + width <= safe.right() || left >= safe.x {
                let x = if (self.side(area) == Side::Left && right + width <= safe.right())
                    || left < safe.x
                {
                    right
                } else {
                    left
                };
                return rect(
                    x,
                    self.y.clamp(safe.y, (safe.bottom() - height).max(safe.y)),
                    width,
                    height,
                );
            }
        }
        let (y, height) = if below >= height || below >= above {
            ((self.bottom() + gap).max(safe.y), height.min(below))
        } else {
            let high = height.min(above);
            (self.y - gap - high, high)
        };
        if height < 152_f32.min(h) {
            let ht = h.min(safe.h);
            return rect(
                x,
                (self.cy() - ht / 2.).clamp(safe.y, (safe.bottom() - ht).max(safe.y)),
                width,
                ht,
            );
        }
        rect(x, y, width, height)
    }
}

#[derive(Debug, Clone)]
pub struct Grid {
    pub screen: Rect,
    pub title: Rect,
    pub toolbar: Rect,
    pub bookmarks: Rect,
    pub page: Rect,
    pub rail: Rect,
    pub dock: Option<Rect>,
    pub compact_dock: bool,
    pub tools: Vec<(Tool, Rect)>,
    pub hidden: Vec<Tool>,
    pub address: Rect,
    pub search: Rect,
    pub step: f32,
    pub title_step: f32,
    pub overlay_title: bool,
}
impl Grid {
    pub fn new(
        w: f32,
        h: f32,
        density: usize,
        style: Style,
        layout: &Layout,
        dock: Option<Side>,
        hide: bool,
        top: bool,
    ) -> Self {
        let screen = rect(0., 0., w, h);
        let narrow = w < 850.;
        let d = if narrow || h < 605. {
            0
        } else {
            density.min(2)
        };
        let th = [38., 48., 54.][d];
        let tool_h = [44., 58., 66.][d];
        let step = [34., 43., 48.][d] - if style == Style::Elegant { 2. } else { 0. };
        let title_step = th - 4.;
        let no_title = hide && !top;
        let mut title = screen.top(th);
        let mut toolbar = screen.below(th).top(tool_h);
        let mut bookmarks = screen.below(th + tool_h).top(if layout.bar {
            layout.bar_height as f32
        } else {
            0.
        });
        let mut page = if hide {
            screen
        } else {
            screen.below(bookmarks.bottom())
        };
        let mut rail = Rect::default();
        if layout.vertical && !hide {
            let rw = (layout.rail as f32).min(w * 0.32);
            rail = match layout.sidebar {
                Side::Left => page.left(rw),
                Side::Right => page.tail(rw),
            };
            page = match layout.sidebar {
                Side::Left => page.skip(rw),
                Side::Right => page.trim(rw),
            }
        }
        if hide && top && layout.vertical {
            let area = screen.below(bookmarks.bottom());
            let width = (layout.rail as f32).min(w * 0.32);
            rail = match layout.sidebar {
                Side::Left => area.left(width),
                Side::Right => area.tail(width),
            };
        }
        if no_title {
            title = Rect::default();
            toolbar = Rect::default();
            bookmarks = Rect::default()
        }
        let mut compact_dock = false;
        let dock = dock.filter(|_| !hide).map(|side| {
            let dw = (layout.dock_width as f32)
                .min((page.w - 304.).max(312.))
                .min(page.w);
            compact_dock = page.w - dw < 304.;
            let col = match side {
                Side::Left => page.left(dw),
                Side::Right => page.tail(dw),
            };
            if !compact_dock {
                page = match side {
                    Side::Left => page.skip(dw),
                    Side::Right => page.trim(dw),
                }
            }
            col
        });
        let mut grid = Self {
            screen,
            title,
            toolbar,
            bookmarks,
            page,
            rail,
            dock,
            compact_dock,
            tools: vec![],
            hidden: vec![],
            address: Rect::default(),
            search: Rect::default(),
            step,
            title_step,
            overlay_title: hide && top,
        };
        if !no_title {
            grid.toolbar(layout)
        }
        grid
    }
    fn toolbar(&mut self, l: &Layout) {
        let band = self.toolbar.inset(8., 5.);
        let step = self.step;
        let reserved = if band.w < 650. {
            142.
        } else if band.w < 980. {
            207.
        } else {
            245.
        };
        let mut search = if l.independent && band.w >= 940. {
            (band.w * 0.18).clamp(194., 319.)
        } else {
            0.
        };
        let all: Vec<_> = l
            .left
            .iter()
            .chain(l.right.iter())
            .filter(|t| !l.hidden.contains(t))
            .copied()
            .collect();
        let mut capacity = ((band.w - reserved - search - 20.) / step).floor().max(3.) as usize;
        if capacity < 11 && search > 0. {
            capacity += ((search + 10.) / step) as usize;
            search = 0.
        }
        let mut pinned = vec![Tool::Menu, Tool::Back];
        for k in l
            .pinned
            .iter()
            .copied()
            .chain([
                Tool::Reload,
                Tool::Proxy,
                Tool::Quick,
                Tool::Forward,
                Tool::Star,
                Tool::Ai,
                Tool::Bookmarks,
                Tool::History,
                Tool::Home,
                Tool::Note,
                Tool::Split,
            ])
            .chain(all.iter().copied())
        {
            if pinned.len()
                >= capacity.saturating_sub(usize::from(!l.more.is_empty() || all.len() > capacity))
            {
                break;
            }
            if all.contains(&k) && !pinned.contains(&k) {
                pinned.push(k)
            }
        }
        self.hidden = all
            .iter()
            .filter(|t| !pinned.contains(t))
            .copied()
            .collect();
        let mut x = band.x;
        let mut right = band.right();
        for &tool in &l.left {
            if pinned.contains(&tool) {
                self.tools
                    .push((tool, rect(x, band.y, step, band.h).pad(1.)));
                x += step
            }
        }
        if !self.hidden.is_empty() || !l.more.is_empty() {
            right -= step;
            self.tools
                .push((Tool::More, rect(right, band.y, step, band.h).pad(1.)))
        }
        for &tool in l.right.iter().rev() {
            if pinned.contains(&tool) {
                right -= step;
                self.tools
                    .push((tool, rect(right, band.y, step, band.h).pad(1.)))
            }
        }
        x += 5.;
        right -= 5.;
        if search > 0. {
            self.search = rect(right - search, band.y, search, band.h);
            right -= search + 10.
        }
        if l.address > 0 && search > 0. {
            let change =
                (l.address as f32 - (right - x)).clamp((142. - (right - x)).min(0.), search - 175.);
            right += change;
            self.search.x += change;
            self.search.w -= change
        }
        self.address = rect(x, band.y, right - x, band.h)
    }
    pub fn slots(
        &self,
        active: Id,
        pair: &[Id],
        stacked: bool,
        ratio: u16,
    ) -> (Vec<(Id, Rect)>, Vec<Rect>) {
        let page = self.page;
        let (min_w, min_h) = match (pair.len(), stacked) {
            (2, false) => (706., 216.),
            (2, true) => (355., 440.),
            _ => (706., 440.),
        };
        // Keep the pair in the model while a small viewport shows a single
        // real view. Resizing alone must not release the other live pages.
        if pair.len() < 2 || page.w < min_w || page.h < min_h {
            return (vec![(active, page)], vec![]);
        }
        let mut slots = vec![];
        let mut gaps = vec![];
        let ratio = (ratio as f32 / 1000.).clamp(0.15, 0.85);
        let split = |r: Rect, vertical: bool| {
            let n = if vertical { r.h } else { r.w };
            let min = (n * 0.4).min(if vertical { 130. } else { 200. });
            let k = ((n - 6.) * ratio)
                .round()
                .clamp(min, (n - min - 6.).max(min));
            if vertical {
                (r.top(k), r.below(k).top(6.), r.below(k + 6.))
            } else {
                (r.left(k), r.skip(k).left(6.), r.skip(k + 6.))
            }
        };
        let (a, g, b) = split(page, stacked);
        gaps.push(g);
        match pair.len() {
            2 => {
                slots.push((pair[0], a));
                slots.push((pair[1], b))
            }
            3 => {
                let (c, g2, d) = split(b, !stacked);
                slots.extend([(pair[0], a), (pair[1], c), (pair[2], d)]);
                gaps.push(g2)
            }
            _ => {
                let (a1, g1, a2) = split(a, !stacked);
                let (b1, g2, b2) = split(b, !stacked);
                slots.extend([(pair[0], a1), (pair[1], b1), (pair[2], a2), (pair[3], b2)]);
                gaps.extend([g1, g2]);
            }
        }
        (slots, gaps)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compact_pair_retains_order_and_restores() {
        let pair = [3, 7];
        for w in [1280., 600., 1280.] {
            let g = Grid::new(
                w,
                760.,
                1,
                Style::Lumen,
                &Layout::presets()[0],
                None,
                false,
                false,
            );
            let (slots, gaps) = g.slots(7, &pair, false, 400);
            if w < 700. {
                assert_eq!(slots, vec![(7, g.page)]);
                assert!(gaps.is_empty())
            } else {
                assert_eq!(slots.iter().map(|p| p.0).collect::<Vec<_>>(), pair);
                assert_eq!(gaps.len(), 1)
            }
        }
    }
    #[test]
    fn toolbar_grid_and_layers() {
        for w in [
            500., 640., 768., 900., 1024., 1240., 1440., 1920., 2560., 3840.,
        ] {
            for h in [390., 480., 720., 900., 1270.] {
                for style in [Style::Lumen, Style::Elegant] {
                    for d in 0..3 {
                        for layout in Layout::presets() {
                            let g = Grid::new(w, h, d, style, &layout, None, false, false);
                            assert!(g.address.w >= 132. && g.address.fits(g.toolbar), "{g:?}");
                            for (_, v) in &g.tools {
                                assert!(!v.intersect(g.address).visible());
                                for height in [240., 388., 660.] {
                                    let popup = v.floating(g.screen, 378., height, false);
                                    assert!(popup.fits(g.screen));
                                    assert!(popup.y < g.bookmarks.bottom() + 10.);
                                    if w > 900. && v.cx() < w / 3. {
                                        assert!(popup.cx() < w * 0.5)
                                    }
                                    if w > 900. && v.cx() > w * 0.67 {
                                        assert!(popup.cx() > w * 0.5)
                                    }
                                }
                            }
                            let (slots, _) = g.slots(1, &[1, 2, 3, 4], false, 560);
                            for &(id, r) in &slots {
                                assert!(r.fits(g.page));
                                for &(other, t) in &slots {
                                    if id != other {
                                        assert!(!r.intersect(t).visible())
                                    }
                                }
                                for scale in [1., 1.25, 1.5, 1.75, 2.] {
                                    let v = r.viewport(1, scale);
                                    assert_eq!(r.clipping(r, scale), [0, 0, v.width, v.height])
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
