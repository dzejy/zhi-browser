//! Snow lives in homepage coordinates; only the immutable wallpaper is shared.
use crate::{
    geometry::{Rect, rect},
    paint::{Drawing, WHITE, opacity},
    theme::Look,
};
use std::time::Instant;
#[derive(Clone, Copy)]
struct Flake {
    x: f32,
    y: f32,
    z: f32,
    phase: f32,
}
struct Puff {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    r: f32,
    life: f32,
    delay: f32,
}
#[derive(Default)]
struct Ledge {
    bins: Vec<f32>,
}
pub struct Snow {
    seed: u32,
    last: Instant,
    phase: f32,
    flakes: Vec<Flake>,
    edges: Vec<Ledge>,
    puffs: Vec<Puff>,
    flare: Option<(f32, f32, f32)>,
    area: Rect,
    rails: Vec<Rect>,
    light: bool,
    hidden: bool,
}
impl Default for Snow {
    fn default() -> Self {
        Self {
            seed: 321905,
            last: Instant::now(),
            phase: 0.,
            flakes: vec![],
            edges: vec![],
            puffs: vec![],
            flare: None,
            area: Rect::default(),
            rails: vec![],
            light: false,
            hidden: false,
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
    pub fn burst(&mut self, x: f32, y: f32, reduced: bool) {
        self.puffs.clear();
        self.flare = None;
        if !reduced {
            self.flare = Some((x, y, 0.));
            for (line, edge) in self.rails.iter().zip(&mut self.edges) {
                for (i, h) in edge.bins.iter().enumerate() {
                    if *h < 0.1 || self.puffs.len() >= 240 {
                        continue;
                    }
                    let px = line.x + (i as f32 + 0.5) * line.w / edge.bins.len() as f32;
                    let d = (px - x).hypot(line.y - y);
                    self.puffs.push(Puff {
                        x: px,
                        y: line.y,
                        vx: (px - x) / d.max(10.) * 115.,
                        vy: -58. - roll(&mut self.seed) * 180.,
                        r: (h * 0.55).clamp(1., 4.),
                        life: 0.75,
                        delay: (d / 2500.).min(0.44),
                    });
                }
            }
            for i in 0..60 {
                let a = i as f32 * 2.4;
                let v = 85. + roll(&mut self.seed) * 230.;
                self.puffs.push(Puff {
                    x,
                    y,
                    vx: v * a.cos(),
                    vy: v * a.sin() - 25.,
                    r: 0.8 + roll(&mut self.seed) * 2.,
                    life: 0.72,
                    delay: 0.,
                })
            }
        }
        for e in &mut self.edges {
            e.bins.fill(0.)
        }
        for f in &mut self.flakes {
            f.y = self.area.y - 10. - roll(&mut self.seed) * self.area.h * 0.45
        }
    }
    pub fn transition(&self) -> bool {
        !self.puffs.is_empty()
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
            "ledges":edges,"puffs":self.puffs.len(),"hidden":self.hidden})
    }
    pub fn update(&mut self, area: Rect, ledges: &[Rect], p: &Look, focus: bool) {
        let dt = self.last.elapsed().as_secs_f32().min(0.075);
        self.last = Instant::now();
        if self.hidden || area.w < 1. || area.h < 1. {
            return;
        }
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
        if !focus {
            self.rails.extend_from_slice(ledges)
        }
        self.rails.push(area.last(1.));
        self.edges.resize_with(self.rails.len(), Ledge::default);
        for (edge, line) in self.edges.iter_mut().zip(&self.rails) {
            let n = (line.w / 7.).ceil().clamp(1., 650.) as usize;
            edge.bins.resize(n, 0.);
            if p.banks == 0 {
                edge.bins.fill(0.)
            }
        }
        if p.reduced {
            self.puffs.clear();
            self.flare = None
        }
        self.puffs.retain_mut(|p| {
            if p.delay > 0. {
                p.delay -= dt;
                return true;
            }
            p.x += p.vx * dt;
            p.y += p.vy * dt;
            p.vy += 345. * dt;
            p.vx *= 1. - 0.4 * dt;
            p.life -= dt;
            p.life > 0.
        });
        if let Some((_, _, t)) = self.flare.as_mut() {
            *t += dt;
            if *t > 0.54 {
                self.flare = None
            }
        }
        let count = ((area.w * area.h / 5800.) * [0., 0.5, 1.1, 2.1][p.snow as usize])
            .clamp(0., 510.) as usize;
        self.flakes.truncate(count);
        while self.flakes.len() < count {
            self.flakes.push(Flake {
                x: area.x + area.w * roll(&mut self.seed),
                y: area.y + area.h * roll(&mut self.seed),
                z: roll(&mut self.seed).powf(1.47),
                phase: roll(&mut self.seed) * std::f32::consts::TAU,
            });
        }
        if p.paused || p.reduced || p.snow == 0 {
            return;
        }
        self.advance(dt, p.banks, focus);
    }
    fn advance(&mut self, dt: f32, banks: u8, focus: bool) {
        let area = self.area;
        self.phase += dt;
        let phase = self.phase;
        if banks == 1 {
            for edge in &mut self.edges {
                for h in &mut edge.bins {
                    *h = (*h - 0.045 * dt).max(0.)
                }
            }
        }
        for f in &mut self.flakes {
            let prev = f.y;
            f.y += (22. + f.z * f.z * 89.) * dt;
            f.x += ((phase * 0.33).sin() * 10.
                + (1.26 * phase + f.phase).sin() * (4. + f.z * 19.)
                + 5.)
                * dt;
            if f.x < area.x {
                f.x += area.w
            }
            if f.x > area.right() {
                f.x -= area.w
            }
            let mut reset = f.y > area.bottom() + 6.;
            if banks != 0 && !focus {
                for (idx, (r, edge)) in self.rails.iter().zip(&mut self.edges).enumerate() {
                    if r.y < area.y || r.y > area.bottom() || f.x < r.x || f.x >= r.right() {
                        continue;
                    }
                    let n = edge.bins.len();
                    let i = (((f.x - r.x) / r.w) * n as f32) as usize;
                    let i = i.min(n - 1);
                    let top = r.y - edge.bins[i];
                    if prev <= top
                        && f.y > top
                        && (idx + 1 == self.rails.len() || roll(&mut self.seed) > 0.45)
                    {
                        let cap = if banks == 1 {
                            4.
                        } else if idx + 1 == self.rails.len() {
                            11.
                        } else {
                            9.
                        };
                        for (k, bin) in edge
                            .bins
                            .iter_mut()
                            .enumerate()
                            .take((i + 3).min(n))
                            .skip(i.saturating_sub(2))
                        {
                            let gain = (1.3 + f.z * 1.15) / (1. + i.abs_diff(k) as f32);
                            *bin = (*bin + gain).min(cap);
                        }
                        reset = true;
                        break;
                    }
                }
            }
            if reset {
                f.x = area.x + area.w * roll(&mut self.seed);
                f.y = area.y - 6. - roll(&mut self.seed) * 42.
            }
        }
    }
    pub fn draw(&self, d: &mut Drawing, near: bool, focus: bool, enabled: bool) {
        let dot = |d: &mut Drawing, x: f32, y: f32, r: f32, alpha: u8| {
            d.box_(rect(x - r, y - r, 2. * r, 2. * r), r, opacity(WHITE, alpha))
        };
        if enabled {
            for f in self.flakes.iter().take(self.visible_flakes()) {
                if (f.z > 0.68) != near || f.y < self.area.y - 6. {
                    continue;
                }
                let radius = 0.8 + f.z * f.z * 2.3;
                let a = ((104. + f.z * 125.) * if focus { 0.44 } else { 1. }) as u8;
                if near && !self.light {
                    dot(d, f.x, f.y, radius + 1.05, a / 6)
                }
                dot(d, f.x, f.y, radius, a)
            }
            if near && !focus {
                for (line, edge) in self.rails.iter().zip(&self.edges) {
                    if edge.bins.iter().any(|h| *h > 0.06) {
                        d.drift(*line, &edge.bins)
                    }
                }
            }
        }
        if near {
            if let Some((x, y, t)) = self.flare {
                let r = 24. + t * 385.;
                d.edge(
                    rect(x - r, y - r, 2. * r, 2. * r),
                    r,
                    0,
                    opacity(WHITE, ((1. - t / 0.54) * 100.) as u8),
                    1.8,
                )
            }
            for p in self.puffs.iter().step_by(if self.light { 2 } else { 1 }) {
                if p.delay <= 0. {
                    dot(d, p.x, p.y, p.r, (p.life * 320.) as u8)
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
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
        assert!(!snow.transition() && snow.flare.is_none());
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
