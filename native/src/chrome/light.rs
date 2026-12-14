//! One immutable pair of repeating light strips, shared by all tabs. The
//! viewport moves, not the pixels in the atlas. Never accumulate per-frame
//! offsets: a dropped frame, occlusion or a 144 Hz monitor must not change speed.
use super::*;
use std::sync::{Arc, OnceLock};

const PERIOD: u32 = 512;
const HEIGHT: u32 = 48;
const COLORS: [Ink; 9] = [
    0xff2446ff, 0xff6c25ff, 0xffdf53ff, 0x5af4a7ff, 0x36defbff, 0x557affff, 0xa461ffff, 0xff46caff,
    0xff306fff,
];

fn spectrum(turn: f64) -> Ink {
    let q = turn.rem_euclid(1.) * COLORS.len() as f64;
    let i = q.floor() as usize % COLORS.len();
    let f = q.fract() as f32;
    mix(
        COLORS[i],
        COLORS[(i + 1) % COLORS.len()],
        f * f * (3. - 2. * f),
    )
}

fn strip(glint: bool) -> &'static Arc<gpui::RenderImage> {
    static COLOR: OnceLock<Arc<gpui::RenderImage>> = OnceLock::new();
    static GLINT: OnceLock<Arc<gpui::RenderImage>> = OnceLock::new();
    (if glint { &GLINT } else { &COLOR }).get_or_init(|| {
        raster(image::RgbaImage::from_fn(PERIOD * 2, HEIGHT, |x, y| {
            let phase = ((x % PERIOD) as f64 + 0.5) / PERIOD as f64;
            let from_base = 1. - (y as f32 + 0.5) / HEIGHT as f32;
            let core = ((0.175 - from_base) / 0.05).clamp(0., 1.);
            let halo = (-7. * from_base * from_base).exp();
            let ink = if glint {
                // A pin of white with a long feathered tail, fading at both ends.
                let t = (phase as f32 - 0.68) * if phase < 0.68 { 9. } else { 25. };
                let a = (-t * t).exp() * (0.48 * core + 0.39 * halo);
                opacity(WHITE, (a * 255.).round() as u8)
            } else {
                let color = spectrum(phase);
                opacity(color, (core.max(0.29 * halo) * 255.).round() as u8)
            };
            image::Rgba(ink.to_be_bytes())
        }))
    })
}

fn source(area: Rect, period: f32, turns: f64) -> Rect {
    let offset = (1. - turns.rem_euclid(1.) as f32) * period;
    rect(area.x - offset, area.y, 2. * period, area.h)
}

pub(super) fn active(
    art: &mut Drawing,
    face: Rect,
    p: Palette,
    elapsed: f64,
    age: f32,
    loading: bool,
) -> bool {
    let width = (face.w - 9.).max(0.);
    if width < 3. {
        return false;
    }
    let moving = !p.reduced && !p.strong;
    let ease = if moving {
        1. - (1. - age / 0.24).clamp(0., 1.).powi(3)
    } else {
        1.
    };
    let width = width * (0.34 + 0.66 * ease);
    let light = face.last(14.).mid(width, 14.);
    if !moving {
        art.box_(light.last(2.3), 1.1, p.focus);
        return false;
    }
    // One full colour cycle per tab, no steps at the join. Keep the gloss
    // independent of network state; starting a request never snaps its phase.
    art.photo(
        light,
        1.,
        source(light, width * 1.07, elapsed / 4.2),
        strip(false),
    );
    let period = (width * 1.44).max(96.);
    let gloss = |art: &mut Drawing, turns| {
        art.photo(light, 1., source(light, period, turns), strip(true));
    };
    gloss(art, elapsed / 2.85);
    if loading {
        gloss(art, elapsed / 1.18 + 0.5);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn spectrum_wraps_and_covers_narrow_and_wide_tabs() {
        assert_eq!(spectrum(0.), spectrum(1.));
        assert_eq!(spectrum(-0.25), spectrum(0.75));
        assert_eq!(spectrum(0.999999), spectrum(0.000001));
        assert_eq!(
            (0..9)
                .map(|i| spectrum(i as f64 / 9.))
                .collect::<std::collections::HashSet<_>>()
                .len(),
            9
        );
        for width in [20., 60., 320., 830.] {
            let r = rect(4., 20., width, 14.);
            for i in 0..100 {
                let texture = source(r, width * 1.07, i as f64 / 73.);
                assert!(texture.x <= r.x && texture.right() >= r.right());
            }
        }
    }
}
