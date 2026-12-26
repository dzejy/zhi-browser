//! Snow lives in homepage coordinates. One unit of motion is one frame of
//! the original Zhi navigation canvas at 60 Hz, independent of refresh rate.
use crate::{
    geometry::{Rect, rect},
    paint::{Drawing, WHITE, opacity},
    prefs::Style,
    theme::Look,
};
use std::{
    collections::VecDeque,
    f32::consts::{FRAC_PI_2, FRAC_PI_4, TAU},
    time::Instant,
};

#[derive(Clone, Copy)]
struct Flake {
    x: f32,
    y: f32,
    r: f32,
    speed: f32,
    wind: f32,
    swing: f32,
    phase: f32,
    opacity: f32,
}
impl Flake {
    fn spawn(seed: &mut u32, area: Rect, initial: bool, storm: Option<f32>) -> Self {
        let mut f = Self {
            x: area.x + area.w * roll(seed),
            y: area.y - if initial { area.h * roll(seed) } else { 10. },
            r: 0.8 + 2.5 * roll(seed),
            speed: 0.4 + 1.2 * roll(seed),
            wind: 0.6 * roll(seed) - 0.3,
            swing: 0.005 + 0.02 * roll(seed),
            phase: TAU * roll(seed),
            opacity: 0.3 + 0.6 * roll(seed),
        };
        if let Some(power) = storm {
            f.accelerate(seed, power)
        }
        f
    }
    fn accelerate(&mut self, seed: &mut u32, power: f32) {
        self.speed = roll(seed) * (10. + power * 15.) + 5. + power * 5.;
        self.wind = (roll(seed) - 0.5) * (15. + power * 25.);
    }
}

struct Trail {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    r: f32,
    life: f32,
    decay: f32,
}
#[derive(Default)]
struct Ledge {
    bins: Vec<f32>,
}
struct Grain {
    edge: usize,
    u: f32,
    height: f32,
    r: f32,
    alpha: f32,
    born: f64,
}
impl Grain {
    fn column(&self, count: usize) -> usize {
        ((self.u * count as f32) as usize).min(count - 1)
    }
    fn raise_surface(&self, edges: &mut [Ledge]) {
        let bins = &mut edges[self.edge].bins;
        let i = self.column(bins.len());
        bins[i] = bins[i].max(self.height + self.r);
    }
    fn at_surface(&self, edges: &[Ledge]) -> bool {
        let bins = &edges[self.edge].bins;
        self.height + self.r == bins[self.column(bins.len())]
    }
}
struct Flare {
    x: f32,
    y: f32,
    age: f32,
}
impl Flare {
    fn ease(t: f32) -> f32 {
        // Invert the x component of cubic-bezier(.16,1,.3,1).
        let mut lo = 0.;
        let mut hi = 1.;
        for _ in 0..10 {
            let u = (lo + hi) * 0.5;
            let x = u * (0.48 + u * (-0.06 + 0.58 * u));
            if x < t { lo = u } else { hi = u }
        }
        1. - (1. - (lo + hi) * 0.5_f32).powi(3)
    }
    fn draw(&self, d: &mut Drawing) {
        // The original 24-unit SVG is eight arms with alternating fork lengths.
        // Only opacity has a midpoint keyframe. Rotation/scale run continuously.
        let t = self.age / 0.9;
        let ease = Self::ease((t * 2.).fract());
        let fade = if t < 0.5 {
            1. - 0.1 * ease
        } else {
            0.9 * (1. - ease)
        };
        let alpha = (fade * 0.9 * 255.) as u8;
        if alpha < 1 {
            return;
        }
        let progress = Self::ease(t);
        let scale = (0.2 + 1.4 * progress) * 70. / 24.;
        let angle = progress * FRAC_PI_2;
        let stroke = 1.5 * scale;
        for i in 0..8 {
            let (s, c) = (angle + i as f32 * FRAC_PI_4).sin_cos();
            let pt = |x: f32, y: f32| {
                (
                    self.x + scale * (x * c - y * s),
                    self.y + scale * (x * s + y * c),
                )
            };
            let (length, spread) = if i % 2 == 0 {
                (6.5, 3.5)
            } else {
                (9.257, 2.758)
            };
            let tip = pt(10., 0.);
            let fork = [pt(length, -spread), tip, pt(length, spread)];
            let arm = [pt(0., 0.), tip];
            let blur = progress * 2.;
            for (weight, a) in [(stroke + 2. * blur, alpha / 5), (stroke, alpha)] {
                let color = opacity(WHITE, a);
                d.line(&arm, weight, color);
                d.line(&fork, weight, color);
            }
        }
    }
}

pub struct Snow {
    seed: u32,
    last: Instant,
    phase: f32,
    flakes: Vec<Flake>,
    edges: Vec<Ledge>,
    grains: VecDeque<Grain>,
    melt: f64,
    trails: VecDeque<Trail>,
    flares: VecDeque<Flare>,
    storm: f32,
    power: f32,
    area: Rect,
    rails: Vec<Rect>,
    light: bool,
    hidden: bool,
    elegant: bool,
}
impl Default for Snow {
    fn default() -> Self {
        Self {
            seed: 321905,
            last: Instant::now(),
            phase: 0.,
            flakes: vec![],
            edges: vec![],
            grains: VecDeque::new(),
            melt: 0.,
            trails: VecDeque::new(),
            flares: VecDeque::new(),
            storm: 0.,
            power: 0.,
            area: Rect::default(),
            rails: vec![],
            light: false,
            hidden: false,
            elegant: false,
        }
    }
}
fn roll(seed: &mut u32) -> f32 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 17;
    *seed ^= *seed << 5;
    *seed as f32 / u32::MAX as f32
}
impl Snow {
    pub fn trail(&mut self, x: f32, y: f32) {
        if self.hidden || !self.area.contains(x, y) {
            return;
        }
        for _ in 0..2 {
            if self.trails.len() >= 512 {
                self.trails.pop_front();
            }
            self.trails.push_back(Trail {
                x: x + (roll(&mut self.seed) - 0.5) * 12.,
                y: y + (roll(&mut self.seed) - 0.5) * 12.,
                r: 1. + roll(&mut self.seed) * 2.5,
                vx: (roll(&mut self.seed) - 0.5) * 1.5,
                vy: (roll(&mut self.seed) - 0.5) * 1.5,
                life: 1.,
                decay: 0.015 + roll(&mut self.seed) * 0.015,
            })
        }
    }
    fn flash(&mut self, x: f32, y: f32) {
        if self
            .flares
            .back()
            .is_some_and(|f| f.age < 0.06 && (f.x - x).hypot(f.y - y) < 35.)
        {
            return;
        }
        if self.flares.len() >= 8 {
            self.flares.pop_front();
        }
        self.flares.push_back(Flare { x, y, age: 0. });
    }
    pub fn click(&mut self, x: f32, y: f32) {
        if self.hidden || !self.area.contains(x, y) {
            return;
        }
        self.flash(x, y);
        let before = self.grains.len();
        self.grains.retain(|a| {
            let rail = self.rails[a.edge];
            let dx = rail.x + a.u * rail.w - x;
            let dy = rail.y - a.height - y;
            dx * dx + dy * dy >= 60. * 60.
        });
        if self.grains.len() != before {
            self.rebuild_surface();
        }
    }
    pub fn burst(&mut self, x: f32, y: f32, reduced: bool) {
        self.power = (self.grains.len() as f32 / 2500.).min(1.);
        self.grains.clear();
        self.rebuild_surface();
        self.storm = 0.;
        if !reduced && !self.flakes.is_empty() {
            self.flash(x, y);
            self.storm = 40. + (80. * self.power).floor();
            for f in &mut self.flakes {
                f.accelerate(&mut self.seed, self.power);
            }
        }
    }
    pub fn transition(&self) -> bool {
        self.storm > 0. || !self.flares.is_empty() || !self.trails.is_empty()
    }
    pub fn static_frame(&mut self) {
        self.last = Instant::now()
    }
    pub fn render_budget(&mut self, light: bool, visible: bool) {
        self.light = light;
        self.hidden = !visible;
        if self.hidden {
            self.static_frame()
        }
    }
    fn visible_flakes(&self) -> usize {
        if self.light {
            self.flakes.len().div_ceil(2)
        } else {
            self.flakes.len()
        }
    }
    #[cfg(feature = "qa")]
    pub fn trace(&self) -> serde_json::Value {
        let first = self.flakes.first().map(|f| [f.x, f.y]);
        let edges = self
            .edges
            .iter()
            .map(|edge| edge.bins.iter().sum::<f32>())
            .collect::<Vec<_>>();
        serde_json::json!({"phase":self.phase,"first":first,"count":self.flakes.len(),"draw":self.visible_flakes(),
            "ledges":edges,"puffs":if self.storm > 0. {self.flakes.len()} else {0},"hidden":self.hidden,
            "trail":self.trails.len(),"clicks":self.flares.len(),"accum":self.grains.len(),"burst":self.storm})
    }
    fn rebuild_surface(&mut self) {
        for edge in &mut self.edges {
            edge.bins.fill(0.);
        }
        for grain in &self.grains {
            grain.raise_surface(&mut self.edges);
        }
    }
    pub fn update(&mut self, area: Rect, ledges: &[Rect], p: &Look, focus: bool) {
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f32().min(0.075);
        self.last = now;
        if self.hidden || area.w < 1. || area.h < 1. {
            return;
        }
        self.elegant = p.style == Style::Elegant;
        if self.area != area {
            let prev = self.area;
            if prev.visible() {
                for f in &mut self.flakes {
                    f.x = area.x + (f.x - prev.x) / prev.w * area.w;
                    f.y = area.y + (f.y - prev.y) / prev.h * area.h;
                }
            }
            self.area = area;
        }
        self.rails.clear();
        self.rails.extend_from_slice(ledges);
        if !ledges
            .last()
            .is_some_and(|r| r.w >= area.w - 2. && r.y >= area.bottom() - 80.)
        {
            self.rails.push(area.last(60.).top(1.));
        }
        let mut dirty = self.edges.len() != self.rails.len();
        if dirty || p.banks == 0 || p.snow == 0 {
            dirty |= !self.grains.is_empty();
            self.grains.clear()
        }
        self.edges.resize_with(self.rails.len(), Ledge::default);
        for (edge, line) in self.edges.iter_mut().zip(&self.rails) {
            let n = (line.w / 5.).ceil().clamp(1., 1200.) as usize;
            dirty |= n != edge.bins.len();
            edge.bins.resize(n, 0.);
        }
        if dirty {
            self.rebuild_surface();
        }
        let count = [0, 90, 180, 360][p.snow as usize];
        self.flakes.truncate(count);
        while self.flakes.len() < count {
            self.flakes
                .push(Flake::spawn(&mut self.seed, area, true, None));
        }
        if p.paused || p.reduced || p.snow == 0 {
            self.trails.clear();
            self.flares.clear();
            self.storm = 0.;
            return;
        }
        self.advance(dt, p.banks, focus);
    }
    fn advance(&mut self, dt: f32, banks: u8, focus: bool) {
        let area = self.area;
        self.phase += dt;
        let frames = dt * 60.;
        self.storm = (self.storm - frames).max(0.);
        let storm = (self.storm > 0.).then_some(self.power);
        self.flares.retain_mut(|f| {
            f.age += dt;
            f.age < 0.9
        });
        self.trails.retain_mut(|t| {
            t.x += t.vx * frames;
            t.y += frames * (t.vy + 0.02 * (frames - 1.));
            t.vy += 0.04 * frames;
            t.life -= t.decay * frames;
            t.life > 0.
        });
        // One shared melt clock avoids touching every resting grain every frame.
        self.melt += f64::from(frames) * if banks == 2 { 0.000015 } else { 0.0008 };
        let limit = if banks == 2 { 10000 } else { 500 };
        let mut dirty = false;
        while self.grains.len() > limit
            || self
                .grains
                .front()
                .is_some_and(|a| self.melt - a.born >= 1.)
        {
            if let Some(old) = self.grains.pop_front() {
                dirty |= old.at_surface(&self.edges);
            }
        }
        let floor = self.rails.len().saturating_sub(1);
        for f in &mut self.flakes {
            let prev = f.y;
            // Midpoint of the original per-frame sinusoidal drift.
            let wind = (f.phase + (frames + 1.) * 0.5 * f.swing).sin() * 0.8 + f.wind;
            f.x += wind * frames;
            f.phase = (f.phase + f.swing * frames) % TAU;
            f.y += f.speed * frames;
            let mut reset =
                f.y > area.bottom() + 20. || f.x < area.x - 40. || f.x > area.right() + 40.;
            if storm.is_none() && f.y >= area.y {
                for (idx, r) in self.rails.iter().enumerate() {
                    if (focus && idx != 0 && idx != floor)
                        || r.w < 1.
                        || r.y < area.y
                        || r.y > area.bottom()
                        || prev > r.y + 3.
                        || f.y < r.y - 3.
                        || f.x < r.x - 10.
                        || f.x > r.right() + 10.
                    {
                        continue;
                    }
                    if banks > 0 && roll(&mut self.seed) < if banks == 2 { 0.85 } else { 0.3 } {
                        let u = (f.x - r.x + (roll(&mut self.seed) - 0.5) * 16.) / r.w;
                        let mut height = 0_f32;
                        for a in self.grains.iter().rev().take(3000) {
                            if a.edge == idx && (a.u - u).abs() * r.w < 10. {
                                height = height.max(a.height + roll(&mut self.seed) * 1.5 + 0.8);
                            }
                        }
                        if self.grains.len() >= limit
                            && let Some(old) = self.grains.pop_front()
                        {
                            dirty |= old.at_surface(&self.edges);
                        }
                        let grain = Grain {
                            edge: idx,
                            u,
                            height,
                            r: f.r * (roll(&mut self.seed) * 0.8 + 1.2),
                            alpha: roll(&mut self.seed) * 0.5 + 0.5,
                            born: self.melt,
                        };
                        // Only removing a column maximum can lower the surface.
                        // New deposits affect one bin, even in a 10,000-grain bank.
                        grain.raise_surface(&mut self.edges);
                        self.grains.push_back(grain);
                    }
                    reset = true;
                    break;
                }
            }
            if reset {
                *f = Flake::spawn(&mut self.seed, area, false, storm);
            }
        }
        if dirty {
            self.rebuild_surface();
        }
    }
    pub fn draw(&self, d: &mut Drawing, near: bool, _focus: bool, enabled: bool) {
        if !enabled {
            return;
        }
        let dot = |d: &mut Drawing, x: f32, y: f32, r: f32, alpha: u8| {
            d.box_(rect(x - r, y - r, 2. * r, 2. * r), r, opacity(WHITE, alpha))
        };
        // Lumen's original full-window canvas sits in front of all six cards.
        if near || self.elegant {
            for f in self.flakes.iter().take(self.visible_flakes()) {
                if self.elegant && (f.r >= 2.5) != near || f.y < self.area.y - f.r {
                    continue;
                }
                dot(d, f.x, f.y, f.r, (f.opacity * 255.) as u8);
            }
        }
        if !near {
            return;
        }
        for t in &self.trails {
            dot(d, t.x, t.y, t.r, (t.life * 204.) as u8);
        }
        // Draw the original round grains while the bank is forming. Merge
        // buried layers under a dense bank, leaving the irregular rim intact.
        let packed = self.grains.len() > if self.light { 650 } else { 2600 };
        if packed {
            for (line, edge) in self.rails.iter().zip(&self.edges) {
                if edge.bins.iter().any(|h| *h > 4.) {
                    d.drift(*line, &edge.bins);
                }
            }
        }
        for a in &self.grains {
            if packed {
                let bins = &self.edges[a.edge].bins;
                if a.height + a.r + 1. < bins[a.column(bins.len())] {
                    continue;
                }
            }
            let rail = self.rails[a.edge];
            let life = (1. - (self.melt - a.born)) as f32;
            dot(
                d,
                rail.x + a.u * rail.w,
                rail.y - a.height,
                a.r,
                (a.alpha * life * 255.) as u8,
            );
        }
        for f in &self.flares {
            f.draw(d);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn incremental_surface_matches_full_scan_across_deposits_and_melting() {
        let mut s = Snow::default();
        let area = rect(0., 0., 640., 180.);
        let rails = [rect(100., 60., 300., 1.)];
        let mut look = Look::default();
        look.paused = true;
        s.update(area, &rails, &look, false);
        for frame in 0..1500 {
            if frame == 600 {
                assert!(s.grains.len() > 500);
            }
            if frame == 800 {
                s.click(200., 60.);
                s.flakes.clear();
            }
            s.advance(1. / 30., if frame < 600 { 2 } else { 1 }, false);
            for (idx, edge) in s.edges.iter().enumerate() {
                let mut expected = vec![0_f32; edge.bins.len()];
                for a in s.grains.iter().filter(|a| a.edge == idx) {
                    let i = a.column(expected.len());
                    expected[i] = expected[i].max(a.height + a.r);
                }
                assert_eq!(edge.bins, expected, "frame {frame}, ledge {idx}");
            }
        }
        assert!(s.grains.is_empty());
    }

    #[test]
    fn pointer_snow_falls_and_clicks_clear_only_the_nearby_bank() {
        let mut s = Snow::default();
        let area = rect(0., 0., 1200., 840.);
        s.update(area, &[], &Look::default(), false);
        assert_eq!(s.flakes.len(), 180);
        s.trail(135., 150.);
        assert_eq!(s.trails.len(), 2);
        let start = s.trails[0].vy;
        s.advance(1. / 60., 2, false);
        assert!((s.trails[0].vy - start - 0.04).abs() < 0.00001);
        for u in [0.25, 0.75] {
            s.grains.push_back(Grain {
                edge: 0,
                u,
                height: 0.,
                r: 2.,
                alpha: 1.,
                born: s.melt,
            });
        }
        s.click(300., area.bottom() - 60.);
        assert_eq!(s.grains.len(), 1);
        assert_eq!(s.grains[0].u, 0.75);
        assert_eq!(s.flares.len(), 1);
        for _ in 0..80 {
            s.advance(1. / 60., 2, false);
        }
        assert!(s.trails.is_empty() && s.flares.is_empty());
    }
    #[test]
    fn storm_strength_tracks_accumulation_and_blocks_resettling() {
        let mut s = Snow::default();
        s.update(rect(0., 0., 1400., 800.), &[], &Look::default(), false);
        for i in 0..2500 {
            s.grains.push_back(Grain {
                edge: 0,
                u: i as f32 / 2500.,
                height: 1.,
                r: 2.,
                alpha: 1.,
                born: s.melt,
            });
        }
        s.burst(200., 300., false);
        assert_eq!(s.storm, 120.);
        assert!(s.flakes.iter().all(|f| (10. ..=35.).contains(&f.speed)));
        for _ in 0..180 {
            s.advance(1. / 120., 2, false);
        }
        assert_eq!(s.storm, 30.);
        assert!(s.grains.is_empty());
        s.burst(200., 300., false);
        assert_eq!(s.storm, 40.);
    }

    #[test]
    fn pause_and_power_preserve_the_exact_scene() {
        let mut snow = Snow::default();
        let mut look = Look::default();
        let area = rect(0., 0., 1480., 800.);
        let rails = [rect(160., 375., 780., 1.)];
        snow.update(area, &rails, &look, false);
        for _ in 0..600 {
            snow.advance(1. / 30., 2, false)
        }
        let first = snow.flakes[0];
        let phase = snow.phase;
        let count = snow.flakes.len();
        let ice = snow.edges[0].bins.clone();
        look.paused = true;
        snow.render_budget(true, true);
        snow.update(area, &rails, &look, false);
        assert_eq!(snow.visible_flakes(), count.div_ceil(2));
        assert_eq!(snow.flakes.len(), count);
        assert_eq!(snow.phase, phase);
        snow.render_budget(false, true);
        snow.update(area, &rails, &look, false);
        assert_eq!(snow.visible_flakes(), count);
        assert_eq!(snow.flakes[0].y, first.y);
        assert_eq!(snow.edges[0].bins, ice);
        look.paused = false;
        snow.render_budget(false, false);
        snow.update(area, &rails, &look, false);
        assert_eq!(snow.phase, phase);
        snow.render_budget(false, true);
        snow.last -= std::time::Duration::from_secs(5);
        snow.update(area, &rails, &look, false);
        assert!(snow.phase > phase && snow.phase - phase < 0.08);
        look.reduced = true;
        snow.burst(140., 200., true);
        snow.update(area, &rails, &look, false);
        assert!(!snow.transition() && snow.flares.is_empty());
    }
    #[test]
    fn snow_settles_clears_and_resumes() {
        let mut s = Snow::default();
        let p = Look::default();
        s.update(
            rect(0., 0., 1400., 800.),
            &[rect(200., 300., 600., 1.)],
            &p,
            false,
        );
        for _ in 0..600 {
            s.advance(1. / 30., 2, false)
        }
        assert!(s.edges.iter().all(|e| e.bins.iter().any(|h| *h > 0.)));
        s.burst(400., 160., false);
        assert!(s.transition());
        assert!(s.edges.iter().all(|e| e.bins.iter().all(|h| *h == 0.)));
        for _ in 0..900 {
            s.advance(1. / 30., 2, false)
        }
        assert!(s.edges.iter().all(|e| e.bins.iter().any(|h| *h > 0.)));
    }
}
