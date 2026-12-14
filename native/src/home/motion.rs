//! Timing and transforms from the published Zhi navigation page.
//! Everything is evaluated in logical pixels and elapsed seconds.
use super::*;
use std::time::Instant;

fn bezier(x: f32, x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
    if x <= 0. || x >= 1. {
        return x.clamp(0., 1.);
    }
    let curve = |a: f32, b: f32, u: f32| 3. * u * (1. - u) * (a * (1. - u) + b * u) + u * u * u;
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..15 {
        let t = (lo + hi) * 0.5;
        if curve(x1, x2, t) < x {
            lo = t;
        } else {
            hi = t;
        }
    }
    curve(y1, y2, (lo + hi) * 0.5)
}

fn ease(x: f32) -> f32 {
    bezier(x, 0.4, 0., 0.2, 1.)
}
fn cycle(time: f32, duration: f32) -> f32 {
    let v = 1. - (time.rem_euclid(duration) * 2. / duration - 1.).abs();
    bezier(v, 0.42, 0., 0.58, 1.)
}

#[derive(Default, Clone, Copy)]
struct Shift {
    start: f32,
    from: f32,
    to: f32,
    now: f32,
}
impl Shift {
    fn update(&mut self, on: bool, time: f32, duration: f32, snap: bool) -> f32 {
        let goal = if on { 1. } else { 0. };
        if self.to != goal {
            self.from = self.now;
            self.to = goal;
            self.start = time;
        }
        self.now = if snap {
            goal
        } else {
            self.from + (goal - self.from) * ease((time - self.start) / duration)
        };
        self.now
    }
}

#[derive(Default)]
pub(super) struct Motion {
    born: Option<Instant>,
    tab: u64,
    open: f32,
    scene: Shift,
    input: Shift,
    z: Shift,
    card: Vec<Shift>,
    link: Vec<Shift>,
    pub clock: f32,
    pub zoom: f32,
    pub footer: f32,
    pub enter: f32,
    pub live: bool,
}

impl Motion {
    pub fn layout(
        &mut self,
        id: u64,
        area: Rect,
        m: &mut Plan,
        p: Palette,
        focus: bool,
        typing: bool,
        hot: bool,
        mouse: (f32, f32),
        left: bool,
    ) {
        let now = Instant::now();
        let t = now
            .duration_since(*self.born.get_or_insert(now))
            .as_secs_f32();
        if self.tab != id {
            self.tab = id;
            self.open = t;
            self.card.clear();
            self.link.clear();
        }
        self.live = p.lumen && !p.reduced;
        let snap = !self.live;
        self.clock = t;
        self.enter = if snap { 2. } else { t - self.open };
        self.zoom = if snap { 1. } else { 1. + 0.05 * cycle(t, 25.) };
        self.footer = if snap { 0. } else { -5. * cycle(t, 4.) };
        let f = self.scene.update(focus, t, 0.6, snap);
        let k = self.input.update(typing, t, 0.4, snap);
        self.z.update(hot, t, 0.4, snap);
        if !p.lumen {
            return;
        }
        let w = area.w;
        let scale: f32 = if w > 1700. {
            2.
        } else if w > 1300. {
            1.6
        } else if w > 900. {
            1.3
        } else {
            1.1
        };
        let row_w = m.search.right() - m.orb.x;
        let limit = if left {
            area.right() - m.orb.x - 12.
        } else {
            w - 32.
        };
        let scale = 1. + f * ((limit / row_w).max(1.).min(scale) - 1.);
        let x = if left {
            m.orb.x
        } else {
            m.orb.x - (scale - 1.) * row_w * 0.5
        };
        let y = m.orb.y + f * (area.y + area.h * 0.27 + 2. - m.orb.y);
        let gap = m.search.x - m.orb.x;
        let z = m.orb.w * scale;
        m.orb = rect(x, y, z, z);
        let search = rect(x + gap * scale, y, m.search.w * scale, m.search.h * scale);
        m.search = search.mid(search.w * (1. + 0.02 * k), search.h * (1. + 0.02 * k));
        m.clock.y += f * (area.h * 0.18 - 30.);
        m.date.y += f * (area.h * 0.18 - 30.);
        self.card.resize(m.cards.len(), Shift::default());
        for (r, i) in &mut m.cards {
            let hover = !focus && r.contains(mouse.0, mouse.1);
            let h = self.card[*i].update(hover, t, 0.35, snap);
            let offset = 36. * (1. - self.arrival(*i)) + 60. * f;
            let size = if snap { 1. } else { 1. + 0.01 * h };
            *r = r
                .mid(r.w * size, r.h * size)
                .moved(0., offset - if snap { 0. } else { 6. * h });
        }
    }
    pub fn arrival(&self, i: usize) -> f32 {
        bezier(
            (self.enter - 0.08 * (i.min(5) + 1) as f32) / 0.6,
            0.16,
            1.,
            0.3,
            1.,
        )
    }
    pub fn fade(&self) -> f32 {
        1. - self.scene.now
    }
    pub fn orb(&self) -> f32 {
        self.z.now
    }
    pub fn search(&self) -> f32 {
        self.input.now
    }
    pub fn hover(&self, i: usize) -> f32 {
        self.card[i].now
    }
    pub fn link(&mut self, n: usize, hot: bool) -> f32 {
        if self.link.len() <= n {
            self.link.resize(n + 1, Shift::default());
        }
        self.link[n].update(hot, self.clock, 0.25, !self.live)
    }
    pub fn changing(&self) -> bool {
        self.live
            && (self.enter < 1.1
                || self.scene.to != self.scene.now
                || self.input.to != self.input.now
                || self.z.to != self.z.now)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_timing_and_reversal() {
        assert_eq!(cycle(0., 25.), 0.);
        assert_eq!(cycle(12.5, 25.), 1.);
        assert_eq!(cycle(25., 25.), 0.);
        let mut f = Shift::default();
        assert_eq!(f.update(true, 0., 0.6, false), 0.);
        let mid = f.update(true, 0.25, 0.6, false);
        assert!(mid > 0. && mid < 1.);
        assert_eq!(f.update(false, 0.25, 0.6, false), mid);
        assert_eq!(f.update(false, 1., 0.6, false), 0.);
        assert_eq!(f.update(true, 1., 0.6, true), 1.);
    }
}
