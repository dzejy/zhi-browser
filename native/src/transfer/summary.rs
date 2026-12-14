//! Browser-owned status strip. No URLs, file names, previews or hit targets.
//! Each metric has a plain label and count, independent of color or position.
use crate::{
    geometry::Rect,
    paint::{CLEAR, Palette, legible, mix, opacity},
    panel::{Panel, Row, Tone},
    ui::Plane,
};

#[derive(Clone, Copy)]
pub enum Summary {
    Counts([(&'static str, usize, Tone); 3]),
    Meter { fraction: f32, tone: Tone },
}

impl Summary {
    pub(super) fn push(m: &mut Panel, items: [(&'static str, usize, Tone); 3]) {
        m.rows.push(Row::Transfer(Self::Counts(items)));
    }

    pub(super) fn meter(m: &mut Panel, fraction: f32, tone: Tone) {
        m.rows.push(Row::Transfer(Self::Meter {
            fraction: fraction.clamp(0., 1.),
            tone,
        }));
    }

    pub fn height(&self) -> f32 {
        match self {
            Self::Counts(_) => 76.,
            Self::Meter { .. } => 14.,
        }
    }

    fn description(&self) -> String {
        match *self {
            Self::Counts([(a, i, _), (b, j, _), (c, k, _)]) => format!("{a} {i}，{b} {j}，{c} {k}"),
            Self::Meter { fraction, .. } => format!("已接收 {}%", (fraction * 100.).floor()),
        }
    }

    pub fn paint(&self, l: &mut Plane, r: Rect, clipped: Rect, p: Palette) {
        let items = match *self {
            Self::Counts(items) => items,
            Self::Meter { fraction, tone } => {
                l.bar(clipped, fraction);
                let body = r.inset(7., 0.);
                let track = body.mid(body.w, if p.lumen { 6. } else { 3. });
                let filled = track.left(track.w * fraction);
                let ink = tone.ink(p);
                l.art.box_(track, track.h * 0.5, p.line);
                if filled.w > 0. {
                    let radius = (filled.w.min(track.h) * 0.5).max(0.);
                    if p.lumen && !p.strong && !p.reduced {
                        // The glint moves only when measured bytes advance.
                        // No timer, animation loop or invented throughput.
                        l.art
                            .sheen(filled, radius, mix(ink, p.focus, 0.56), ink, 90., CLEAR);
                        let tip = filled.tail(30.);
                        l.art.sheen(
                            tip,
                            tip.w.min(track.h) * 0.5,
                            CLEAR,
                            opacity(p.text, 156),
                            90.,
                            CLEAR,
                        );
                    } else {
                        l.art.box_(filled, radius, ink);
                    }
                }
                return;
            }
        };
        l.describe(clipped, &self.description(), gpui::Role::Status);
        let area = r.inset(3., 5.);
        let compact = area.w < 280.;
        let fancy = p.lumen && !p.strong;
        let gap = if p.lumen { 5. } else { 0. };
        let width = ((area.w - gap * 2.) / 3.).max(0.);
        if width < 1. {
            return;
        }
        if !p.lumen {
            l.art.box_(area.top(1.), 0., p.line);
            l.art.box_(area.last(1.), 0., p.line);
        }
        for (i, (name, n, tone)) in items.into_iter().enumerate() {
            let cell = area.skip(i as f32 * (width + gap)).left(width);
            let accent = if n == 0 { p.muted } else { tone.ink(p) };
            let value = n.to_string();
            let size = if value.len() > 5 || compact {
                16.
            } else if p.lumen {
                23.
            } else {
                20.
            };
            if p.lumen {
                // Tint is derived from the selected theme. Keep strong
                // contrast mode flat, fully opaque and text-first.
                let base = if fancy {
                    mix(p.panel, accent, 0.10)
                } else {
                    p.panel
                };
                l.art.edge(
                    cell,
                    10.,
                    base,
                    if fancy {
                        mix(p.line, accent, 0.29)
                    } else {
                        p.line
                    },
                    1.,
                );
                if fancy {
                    l.art
                        .sheen(cell.pad(1.), 9., opacity(accent, 20), CLEAR, 162., CLEAR);
                    let beam = cell.inset(12., 0.).top(2.);
                    l.art
                        .sheen(beam, 1., accent, opacity(accent, 28), 90., CLEAR);
                }
                let target = if p.strong { 7. } else { 4.55 };
                let veil = if fancy { mix(base, accent, 0.08) } else { base };
                let text = legible(p.text, veil, target);
                let caption = legible(accent, veil, target);
                l.art
                    .middle(cell.below(4.).top(34.), value, size, 680., text);
                l.art
                    .middle(cell.last(29.).cut(6.), name, 12.5, 530., caption);
            } else {
                if i > 0 {
                    l.art.box_(cell.inset(0., 12.).left(1.), 0., p.line);
                }
                let body = cell.inset(if compact { 5. } else { 11. }, 6.);
                l.art.left(body.top(22.), name, 12., 460., p.muted);
                l.art.left(body.last(31.), value, size, 600., accent);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn status_readout_retains_zeros_and_full_counts() {
        let values = Summary::Counts([
            ("可选", 10013, Tone::Good),
            ("跳过", 0, Tone::Warn),
            ("源文件", 80, Tone::Accent),
        ]);
        assert_eq!(values.description(), "可选 10013，跳过 0，源文件 80");
    }
}
