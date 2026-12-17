//! The tab underline lives in the compositor. Only its opening transition
//! needs layout frames; moving the light never rebuilds the browser shell.
use super::*;
use gpui::{self as g, point, prelude::*, px, rgba, size};
use std::time::Duration;

const COLORS: [Ink; 8] = [
    0xff285dff, 0xff8240ff, 0xffdf68ff, 0x49f5bfff, 0x28dcffff, 0x597cffff, 0xac63ffff, 0xff46b7ff,
];

// Fixed-size, alpha-only masks. Reuse them at every tab width and scale
// their transforms (not their rasterization) on resize and tab entry.
const WAVE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="384" height="8">
<defs><linearGradient id="a" gradientUnits="userSpaceOnUse" x1="0" x2="128" spreadMethod="repeat">
<stop offset=".36" stop-opacity="0"/><stop offset=".415" stop-opacity=".38"/>
<stop offset=".49" stop-opacity="1"/><stop offset=".51" stop-opacity="1"/>
<stop offset=".585" stop-opacity=".38"/><stop offset=".64" stop-opacity="0"/>
</linearGradient></defs>
<g fill="url(#a)"><rect width="384" height="1" y="7"/>
<rect width="384" height="1" y="6" opacity=".17"/>
<rect width="384" height="1" y="5" opacity=".074"/>
<rect width="384" height="2" y="3" opacity=".025"/></g></svg>"##;

const SPARK: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="112" height="8">
<defs><linearGradient id="b"><stop stop-opacity="0"/><stop offset=".56" stop-opacity=".17"/>
<stop offset=".79" stop-opacity=".65"/><stop offset=".84" stop-opacity="1"/>
<stop offset=".89" stop-opacity=".45"/><stop offset="1" stop-opacity="0"/></linearGradient></defs>
<g fill="url(#b)"><rect width="112" height="1" y="7"/><rect width="112" height="1" y="6" opacity=".32"/>
<path d="M0 6Q87 6 94 1Q99 6 112 6Z" opacity=".14"/></g></svg>"##;

pub(crate) struct Beam {
    area: Rect,
    loading: bool,
    color: Ink,
    moving: bool,
    shade: Ink,
}

impl Beam {
    pub(crate) fn element(self, dpi: f32) -> impl IntoElement {
        let dpi = dpi.max(1.);
        let r = self.area;
        let x = (r.x * dpi).round() / dpi;
        let width = ((r.right() * dpi).round() / dpi - x).max(1. / dpi);
        let height = 8. / dpi;
        let y = (r.bottom() * dpi).round() / dpi - height;
        let mut line = g::div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(width))
            .h(px(height))
            .overflow_hidden()
            .child(
                g::div()
                    .absolute()
                    .bottom_0()
                    .w_full()
                    .h(px(1. / dpi))
                    .bg(rgba(if self.moving {
                        opacity(self.color, 76)
                    } else {
                        self.color
                    })),
            );
        if !self.moving {
            return line;
        }

        let sprite =
            |mask: &[u8], tex: f32, ink: Ink, start: f32, distance: f32, w: f32, ms: u64| {
                let pose = |dx| {
                    g::Transformation::translate(point(px(dx), px(0.)))
                        .with_scaling(size(w / tex, 1. / dpi))
                };
                g::svg()
                    .data(mask)
                    .absolute()
                    .left(px(-tex / 2.))
                    .top(px(height * 0.5 - 4.))
                    .w(px(tex))
                    .h(px(8.))
                    .text_color(rgba(ink))
                    .with_timed_transformation(
                        g::TimedTransformation::new(Duration::from_millis(ms))
                            .from(pose(start))
                            .to(pose(start + distance)),
                    )
            };
        // GPUI culls sprites outside their mask at insertion. Three repeated
        // cycles per colour keep every layer in view before and after wrap.
        let period = width * 1.18;
        for (i, ink) in COLORS.iter().enumerate() {
            let start = (i as f32 / COLORS.len() as f32 - 0.5) * period;
            line = line.child(sprite(WAVE, 384., *ink, start, period, 3. * period, 3850));
        }
        let w = (width * 0.38).clamp(22., 128.);
        line = line.child(sprite(
            SPARK,
            112.,
            0xffffffde,
            -w * 0.45,
            width + w,
            w,
            2340,
        ));
        if self.loading {
            line = line.child(sprite(
                SPARK,
                112.,
                0xffefbbab,
                -w * 0.45,
                width + w,
                w,
                1080,
            ));
        }
        // Feather only the very ends so no rectangular bars remain.
        let fade = (width * 0.12).min(16.);
        for left in [true, false] {
            line = line.child(
                g::div()
                    .absolute()
                    .w(px(fade))
                    .bottom_0()
                    .h(px(3. / dpi))
                    .left(px(if left { 0. } else { width - fade }))
                    .bg(g::linear_gradient(
                        if left { 90. } else { 270. },
                        g::linear_color_stop(rgba(self.shade), 0.),
                        g::linear_color_stop(rgba(opacity(self.shade, 0)), 1.),
                    )),
            );
        }
        line
    }
}

fn extent(w: f32, age: f32, moving: bool) -> f32 {
    let full = (w - 2. * (w * 0.08).min(8.)).max(0.);
    if !moving {
        return full;
    }
    full * (1. - (1. - age / 0.28).clamp(0., 1.).powi(4))
}

pub(super) fn active(l: &mut Plane, face: Rect, p: Palette, age: f32, loading: bool, power: bool) {
    let moving = !p.reduced && !p.strong && !power;
    let width = extent(face.w, age, moving);
    if width < 1. {
        return;
    }
    l.tab_light = Some(Beam {
        area: face.last(8.).mid(width, 8.),
        color: p.focus,
        moving,
        loading,
        shade: mix(p.base, p.focus, 0.078),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grows_from_center_and_respects_reduced_motion() {
        for width in [19., 64., 160., 320., 840.] {
            let full = extent(width, 1., true);
            assert!(full > 0. && full < width);
            assert_eq!(extent(width, 0., false), full);
            assert_eq!(extent(width, 0., true), 0.);
            assert!((0..30).all(|i| extent(width, i as f32 / 100., true)
                <= extent(width, (i + 1) as f32 / 100., true)));
        }
    }
}
