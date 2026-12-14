//! Rolling intervals between samples on the same foreground surface.  This
//! describes GPUI scheduling and scene preparation, not GPU presentation.  A
//! mode change cannot mutate settings, identity, actions, layout or hit areas.
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};
const HISTORY: usize = 180;

#[derive(Default)]
struct Load {
    slow: u8,
    fast: u8,
    light: bool,
}
impl Load {
    fn accept(&mut self, ms: u32) {
        if self.light {
            // Recovery needs sustained headroom at the reduced 40ms cadence.
            self.fast = if ms <= 69 {
                self.fast.saturating_add(1)
            } else {
                self.fast.saturating_sub(4)
            };
            if self.fast >= 32 {
                *self = Self::default()
            }
        } else {
            self.slow = if ms >= 78 {
                self.slow.saturating_add(1)
            } else {
                self.slow.saturating_sub(1)
            };
            if self.slow >= 8 {
                self.light = true;
                self.slow = 0
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct Frames {
    samples: VecDeque<(u32, u32)>,
    view: Option<(u64, bool)>,
    since: Option<Instant>,
    load: Load,
    power: bool,
    count: u64,
    #[cfg(feature = "qa")]
    stimulus: u8,
    #[cfg(feature = "qa")]
    probe: bool,
}
impl Frames {
    pub(crate) fn new() -> Self {
        Self {
            samples: VecDeque::with_capacity(HISTORY),
            #[cfg(feature = "qa")]
            probe: std::env::args().any(|a| a == "--qa-quality"),
            ..Self::default()
        }
    }
    #[cfg(feature = "qa")]
    pub(crate) fn inject(&mut self, key: &str) -> bool {
        if !self.probe {
            return false;
        }
        // Only the input to the policy is synthetic. Raw samples and clocks
        // are always real. No system power or accessibility setting is changed.
        self.stimulus = match key {
            "f21" => 1,
            "f22" => 2,
            "f23" => 3,
            "f24" => 0,
            _ => return false,
        };
        true
    }
    pub(super) fn active(&self, foreground: bool) -> bool {
        #[cfg(feature = "qa")]
        if self.probe {
            return true;
        }
        foreground
    }
    pub(super) fn drive(
        &mut self,
        animation: bool,
        active: bool,
        ws: u64,
        home: bool,
        low_power: bool,
    ) {
        let new = if animation && active {
            Some((ws, home))
        } else {
            None
        };
        #[cfg(feature = "qa")]
        let low_power = low_power || self.stimulus == 3;
        if self.view != new || self.power != low_power {
            self.since = None;
            self.load = Load::default();
        }
        self.view = new;
        self.power = low_power;
    }
    pub(super) fn record(&mut self, start: Instant) {
        if self.view.is_none() {
            return;
        }
        let Some(last) = self.since.replace(start) else {
            return;
        };
        let gap = start.saturating_duration_since(last);
        // Skip extra paint requests batched into one compositor interval
        // as well as idle gaps after a suspend or native modal interaction.
        if gap < Duration::from_millis(8) {
            self.since = Some(last);
            return;
        }
        if gap > Duration::from_secs(2) {
            self.load = Load::default();
            return;
        }
        let micros = gap.as_micros() as u32;
        if self.samples.len() >= HISTORY {
            self.samples.pop_front();
        }
        self.samples.push_back((
            micros,
            start.elapsed().as_micros().min(u32::MAX as u128) as u32,
        ));
        self.count = self.count.saturating_add(1);
        if !self.power {
            let delay = micros / 1000;
            #[cfg(feature = "qa")]
            let delay = match self.stimulus {
                1 => 96,
                2 => 35,
                _ => delay,
            };
            self.load.accept(delay)
        }
    }
    pub(crate) fn light(&self) -> bool {
        self.power || self.load.light
    }
    /// On a live surface the compositor supplies the cadence. Polling is only
    /// for reduced-cost modes and as a fallback after a stalled frame source.
    pub(super) fn display_synced(&self) -> bool {
        self.view.is_some() && !self.light()
    }
    pub(crate) fn interval(&self) -> u128 {
        if self.power {
            55
        } else if self.load.light {
            40
        } else {
            0
        }
    }
    pub(crate) fn description(&self) -> &'static str {
        if self.power {
            "低电量或节电 · 减少飘雪与刷新"
        } else if self.load.light {
            "连续帧延迟 · 临时减少飘雪与刷新"
        } else {
            "按外观偏好绘制"
        }
    }
    fn stats(&self) -> [u32; 5] {
        let mut frames = self.samples.iter().map(|a| a.0).collect::<Vec<_>>();
        let mut costs = self.samples.iter().map(|a| a.1).collect::<Vec<_>>();
        frames.sort_unstable();
        costs.sort_unstable();
        let decile = |v: &[u32], n: usize| {
            v.get((v.len() * n).div_ceil(100).saturating_sub(1))
                .copied()
                .unwrap_or(0)
        };
        [
            decile(&frames, 50),
            decile(&frames, 95),
            decile(&costs, 50),
            decile(&costs, 95),
            frames.iter().filter(|&&v| v >= 78000).count() as u32,
        ]
    }
    pub(crate) fn summary(&self) -> Option<String> {
        if self.samples.len() < 3 {
            return None;
        }
        let [p50, p95, _, cost, late] = self.stats();
        Some(format!(
            "近 {} 帧 · 间隔 {:.1} / {:.1} ms\n场景准备 P95 {:.1} ms · ≥78 ms 间隔 {late} 次",
            self.samples.len(),
            p50 as f32 / 1000.,
            p95 as f32 / 1000.,
            cost as f32 / 1000.
        ))
    }
    #[cfg(feature = "qa")]
    pub(super) fn trace(&self) -> serde_json::Value {
        if !self.probe {
            return serde_json::Value::Null;
        }
        serde_json::json!({"sample":self.count,"stimulus":self.stimulus,"light":self.light(),"battery":self.power,
            "animation":self.view.is_some(),"interval":self.interval(),"stats":self.stats(),"latest_us":self.samples.back()})
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn isolated_delays_do_not_disable_full_detail() {
        let mut s = Load::default();
        for _ in 0..12 {
            for ms in [81, 40, 94, 31, 151, 20] {
                s.accept(ms)
            }
        }
        assert!(!s.light);
        for _ in 0..8 {
            s.accept(90)
        }
        assert!(s.light);
        for _ in 0..31 {
            s.accept(42)
        }
        assert!(s.light);
        s.accept(42);
        assert!(!s.light);
    }
    #[test]
    fn power_hiding_and_switches_reset_pressure_without_persistence() {
        let mut f = Frames::default();
        f.drive(true, true, 12, true, false);
        for _ in 0..12 {
            f.load.accept(96)
        }
        assert_eq!(f.interval(), 40);
        f.drive(true, true, 13, true, false);
        assert!(f.display_synced());
        assert_eq!(f.interval(), 0);
        f.drive(true, true, 13, true, true);
        assert!(!f.display_synced());
        assert_eq!(f.interval(), 55);
        f.drive(true, true, 13, true, false);
        assert!(f.display_synced());
        assert_eq!(f.interval(), 0);
        f.record(Instant::now());
        f.drive(false, true, 13, true, false);
        assert!(f.since.is_none());
        assert!(!f.display_synced());
        f.drive(true, false, 13, true, false);
        assert!(f.view.is_none());
    }
    #[test]
    fn percentiles_include_only_the_last_180_intervals() {
        let mut f = Frames::new();
        f.drive(true, true, 1, true, false);
        let base = Instant::now() - Duration::from_secs(20);
        for i in 0..200 {
            f.record(base + Duration::from_millis(i * 35))
        }
        assert_eq!(f.samples.len(), HISTORY);
        assert_eq!(f.count, 199);
        assert_eq!(f.stats()[..2], [35000, 35000]);
    }
}
