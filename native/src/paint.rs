//! A retained frame contains only browser-owned primitives. The material pass
//! samples the decoded wallpaper, never another page, surface or screen.
use crate::{
    geometry::Rect,
    prefs::{FONTS, Prefs, Style},
};
use gpui::{self as g, point, px, rgba, size};
use std::sync::Arc;
pub type Ink = u32;
pub const WHITE: Ink = 0xffffffff;
pub const BLACK: Ink = 0x000000ff;
pub const CLEAR: Ink = 0;
pub const TEXT: &str = "Microsoft YaHei UI";
pub const LATIN: &str = "Segoe UI";
pub const EMOJI: &str = "Segoe UI Emoji";
pub const SYMBOL: &str = "Segoe UI Symbol";

pub fn solid(rgb: u32) -> Ink {
    rgb << 8 | 255
}
pub fn opacity(c: Ink, a: u8) -> Ink {
    c & 0xffffff00 | a as u32
}
pub fn mix(a: Ink, b: Ink, t: f32) -> Ink {
    let k = t.clamp(0., 1.);
    let lane = |i: u32| {
        ((((a >> i) & 255) as f32 * (1. - k) + ((b >> i) & 255) as f32 * k).round() as u32) << i
    };
    lane(24) | lane(16) | lane(8) | lane(0)
}
pub fn luminance(c: Ink) -> f32 {
    let v = |i: u32| {
        let f = ((c >> i) & 255) as f32 / 255.;
        if f <= 0.04045 {
            f / 12.92
        } else {
            ((f + 0.055) / 1.055).powf(2.4)
        }
    };
    v(24) * 0.2126 + v(16) * 0.7152 + v(8) * 0.0722
}
pub fn contrast(a: Ink, b: Ink) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}
pub fn legible(c: Ink, bg: Ink, min: f32) -> Ink {
    if contrast(c, bg) >= min {
        return c;
    }
    let dest = if contrast(BLACK, bg) > contrast(WHITE, bg) {
        BLACK
    } else {
        WHITE
    };
    for i in 1..=24 {
        let new = mix(c, dest, i as f32 / 24.);
        if contrast(new, bg) >= min {
            return new;
        }
    }
    dest
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub base: Ink,
    pub panel: Ink,
    pub key: Ink,
    pub raised: Ink,
    pub line: Ink,
    pub outline: Ink,
    pub text: Ink,
    pub muted: Ink,
    pub accent: Ink,
    pub focus: Ink,
    pub warn: Ink,
    pub good: Ink,
    pub bad: Ink,
    pub selected: Ink,
    pub on: Ink,
    pub soft: Ink,
    pub lumen: bool,
    pub dark: bool,
    pub strong: bool,
    pub reduced: bool,
    pub radius: f32,
    pub family: &'static str,
}
impl Palette {
    pub fn new(p: &Prefs) -> Self {
        Self::from_look(&crate::theme::Look::global(p))
    }
    pub fn from_look(p: &crate::theme::Look) -> Self {
        let dark = p.dark;
        let strong = p.contrast;
        let mut hue = solid(p.base());
        if dark {
            hue = legible(hue, WHITE, if strong { 12.0 } else { 7.2 })
        }
        let lumen = p.style == Style::Lumen;
        let base = if dark {
            if strong { mix(hue, BLACK, 0.64) } else { hue }
        } else {
            mix(hue, WHITE, if strong { 0.98 } else { 0.91 })
        };
        let panel = if dark {
            mix(base, WHITE, 0.034)
        } else {
            mix(base, WHITE, 0.50)
        };
        let text = if dark {
            if strong { WHITE } else { 0xf6f8ffff }
        } else {
            if strong { BLACK } else { 0x172039ff }
        };
        let key = mix(panel, text, if dark { 0.05 } else { 0.038 });
        let raised = mix(panel, text, if dark { 0.09 } else { 0.068 });
        let line = mix(
            panel,
            text,
            if strong {
                0.56
            } else if dark {
                0.17
            } else {
                0.19
            },
        );
        let target = if strong { 7.0 } else { 4.60 };
        // The same foreground is used on the base, panel, key and hover
        // surfaces. A near-black user accent may contrast with a raised tile
        // yet disappear into the base. Always choose one polarity for all.
        let edge = mix(base, text, 0.055);
        let worst = if (luminance(edge) > luminance(raised)) == dark {
            edge
        } else {
            raised
        };
        let safe = |color, min| {
            let limit = luminance(worst);
            let valid = |v| {
                if dark {
                    luminance(v) >= limit && contrast(v, worst) >= min
                } else {
                    luminance(v) <= limit && contrast(v, worst) >= min
                }
            };
            if valid(color) {
                return color;
            }
            let end = if dark { WHITE } else { BLACK };
            for i in 1..=32 {
                let v = mix(color, end, i as f32 / 32.);
                if valid(v) {
                    return v;
                }
            }
            end
        };
        let ink = |c| safe(c, target);
        let outline = safe(mix(panel, text, if strong { 0.61 } else { 0.35 }), 3.12);
        let focus = safe(solid(p.accent()), 3.20);
        let accent = ink(focus);
        // The tint is derived from the chosen accent, never from the wallpaper.
        // Keep the saturated pigment for fills and adapt text/rings separately.
        let pigment = solid(p.accent());
        let selected = mix(
            if dark { panel } else { 0x17171aff },
            pigment,
            if strong {
                0.38
            } else if dark {
                0.56
            } else {
                0.71
            },
        );
        let on = legible(WHITE, selected, target);
        // Preserve hue while bounding the tinted selection by the card used
        // to choose text and focus colors, including a near-white custom hue.
        let mut soft = mix(panel, focus, if dark { 0.14 } else { 0.15 });
        for _ in 0..10 {
            if (luminance(soft) - luminance(raised)) * if dark { 1. } else { -1. } <= 0. {
                break;
            }
            soft = mix(soft, panel, 0.15);
        }
        Self {
            base,
            panel,
            key,
            raised,
            line,
            outline,
            text,
            muted: ink(mix(panel, text, 0.69)),
            accent,
            focus,
            warn: ink(0xffc37aff),
            good: ink(0x5edcb8ff),
            bad: ink(0xff9098ff),
            selected,
            on,
            soft,
            lumen,
            dark,
            strong,
            reduced: p.reduced,
            radius: if lumen { 12. } else { 6. },
            family: FONTS[p.font],
        }
    }
}

pub fn bounds(r: Rect) -> g::Bounds<g::Pixels> {
    g::Bounds::new(point(px(r.x), px(r.y)), size(px(r.w), px(r.h)))
}
pub fn raster(mut rgba: image::RgbaImage) -> Arc<g::RenderImage> {
    for px in rgba.pixels_mut() {
        px.0.swap(0, 2)
    }
    Arc::new(g::RenderImage::new(vec![image::Frame::new(rgba)]))
}
/// Compress bright snow and cloud highlights before adding the specular rim.
/// Dark details remain separate and the hue is sampled underneath each card.
pub fn frost_color(c: Ink) -> Ink {
    let y = luminance(c);
    if y <= 0.085 {
        return c;
    }
    // Keep headroom for the specular edge, cloud-tinted fill and
    // translucent keycaps, including at minimum user-selected frosting.
    let target = 0.085 + 0.046 * (1. - (-(y - 0.085) * 6.85).exp());
    let factor = (target / y).powf(1. / 2.3).clamp(0., 1.);
    mix(BLACK, c, factor)
}
pub struct Wallpaper {
    pub photo: Arc<g::RenderImage>,
    pub frost: Arc<g::RenderImage>,
    pub glass16: Arc<g::RenderImage>,
    pub glass22: Arc<g::RenderImage>,
    pub veil: Arc<g::RenderImage>,
    pub aspect: f32,
    samples: image::RgbImage,
}
impl Wallpaper {
    pub fn built_in() -> Self {
        let img = image::load_from_memory(include_bytes!(
            "../../src/renderer/src/assets/images/snow-1920.jpg"
        ))
        .expect("included landscape");
        Self::from_image(img)
    }
    pub fn from_image(img: image::DynamicImage) -> Self {
        use image::imageops::{self, FilterType};
        let aspect = img.width() as f32 / img.height().max(1) as f32;
        let samples = img.resize(72, 72, FilterType::Triangle).to_rgb8();
        let texture = img.resize(480, 480, FilterType::Triangle).to_rgba8();
        // Match the original 16px / 22px backdrop filters at the reference
        // width. Cache both once, then translate/zoom with the same UVs.
        let mut backdrop = texture.clone();
        for px in backdrop.pixels_mut() {
            for c in &mut px.0[..3] {
                *c = (*c as f32 * 0.82).round() as u8;
            }
        }
        let glass16 = raster(imageops::fast_blur(&backdrop, 4.));
        let glass22 = raster(imageops::fast_blur(&backdrop, 5.5));
        let mut frost = imageops::fast_blur(&texture, 6.3);
        for px in frost.pixels_mut() {
            let [red, green, blue, _] = px.0;
            let mapped = frost_color(u32::from_be_bytes([red, green, blue, 255]));
            *px = image::Rgba(mapped.to_be_bytes());
        }
        let frost = raster(frost);
        // Soft local falloff behind the white clock. It fades into the
        // wallpaper without introducing a rectangular header or a new card.
        let veil = raster(image::RgbaImage::from_fn(256, 128, |x, y| {
            let x = (x as f32 + 0.5) / 128. - 1.;
            let y = (y as f32 + 0.5) / 64. - 1.;
            let distance = (x * x + y * y).sqrt();
            let edge = ((1. - distance) * 2.36).clamp(0., 1.);
            let alpha = (edge * edge * (3. - 2. * edge) * 162.) as u8;
            image::Rgba([10, 29, 48, alpha])
        }));
        let img = if img.width() > 3200 || img.height() > 3200 {
            img.resize(3200, 3200, FilterType::Triangle)
        } else {
            img
        };
        let img = img.into_rgba8();
        let softness = (img.width() as f32 / 1480.).clamp(0.6, 2.1);
        Self {
            aspect,
            photo: raster(imageops::fast_blur(&img, softness)),
            frost,
            glass16,
            glass22,
            veil,
            samples,
        }
    }
    pub fn cover(&self, r: Rect) -> Rect {
        let w = r.w.max(r.h * self.aspect);
        r.mid(w, w / self.aspect)
    }
    pub fn sample(&self, r: Rect, cover: Rect) -> Ink {
        let pick = |pos: f32, start: f32, extent: f32, n: u32| {
            (((pos - start) / extent).clamp(0., 1.) * (n - 1) as f32).round() as u32
        };
        let (w, h) = (self.samples.width(), self.samples.height());
        let mut sum = [0u32; 3];
        for dy in 0..3 {
            for dx in 0..4 {
                let x = pick(r.x + (dx as f32 + 0.5) * r.w / 4., cover.x, cover.w, w);
                let y = pick(r.y + (dy as f32 + 0.5) * r.h / 3., cover.y, cover.h, h);
                for (n, c) in sum.iter_mut().zip(self.samples.get_pixel(x, y).0) {
                    *n += c as u32
                }
            }
        }
        (sum[0] / 12) << 24 | (sum[1] / 12) << 16 | (sum[2] / 12) << 8 | 255
    }
}

pub enum Mark {
    Paragraph(Rect, f32, std::rc::Rc<g::WrappedLine>),
    Quad {
        rect: Rect,
        r: f32,
        a: Ink,
        b: Ink,
        deg: f32,
        line: Ink,
        weight: f32,
    },
    Shadow {
        rect: Rect,
        r: f32,
        tint: Ink,
        blur: f32,
        y: f32,
    },
    Image {
        rect: Rect,
        r: f32,
        source: Rect,
        image: Arc<g::RenderImage>,
    },
    Word {
        rect: Rect,
        text: String,
        face: &'static str,
        pt: f32,
        weight: f32,
        color: Ink,
        align: g::TextAlign,
    },
    Stroke(Vec<(f32, f32)>, f32, Ink),
    Drift(Rect, Vec<f32>),
}
#[derive(Default)]
pub struct Drawing {
    list: Vec<(Option<Rect>, Mark)>,
    clip: Option<Rect>,
    alpha: Option<f32>,
    groups: Vec<(f32, Drawing)>,
}
impl Drawing {
    // Only split a canvas during an actual fade. This keeps pre-blurred
    // images, borders and glyphs on the same opacity curve, with no uploads.
    pub fn fade(&mut self, alpha: f32) {
        let alpha = alpha.clamp(0., 1.);
        let current = self.alpha.unwrap_or(1.);
        if current != alpha {
            if !self.list.is_empty() {
                let group = Self {
                    list: std::mem::take(&mut self.list),
                    ..Default::default()
                };
                self.groups.push((current, group));
            }
            self.alpha = Some(alpha);
        }
    }
    pub fn canvases(mut self) -> impl Iterator<Item = (f32, Self)> {
        let groups = std::mem::take(&mut self.groups);
        groups
            .into_iter()
            .chain(std::iter::once((self.alpha.unwrap_or(1.), self)))
    }
    pub fn paragraph(&mut self, rect: Rect, height: f32, line: std::rc::Rc<g::WrappedLine>) {
        self.push(Mark::Paragraph(rect, height, line))
    }
    fn push(&mut self, mark: Mark) {
        self.list.push((self.clip, mark))
    }
    pub fn mask(&mut self, clip: Option<Rect>) -> Option<Rect> {
        std::mem::replace(&mut self.clip, clip)
    }
    pub fn box_(&mut self, rect: Rect, r: f32, c: Ink) {
        self.push(Mark::Quad {
            rect,
            r,
            a: c,
            b: c,
            deg: 180.,
            line: CLEAR,
            weight: 0.,
        })
    }
    pub fn edge(&mut self, rect: Rect, r: f32, c: Ink, line: Ink, weight: f32) {
        self.push(Mark::Quad {
            rect,
            r,
            a: c,
            b: c,
            deg: 180.,
            line,
            weight,
        })
    }
    pub fn sheen(&mut self, rect: Rect, r: f32, a: Ink, b: Ink, deg: f32, line: Ink) {
        self.push(Mark::Quad {
            rect,
            r,
            a,
            b,
            deg,
            line,
            weight: if line == CLEAR { 0. } else { 1. },
        })
    }
    pub fn shade(&mut self, rect: Rect, r: f32, tint: Ink, blur: f32, y: f32) {
        self.push(Mark::Shadow {
            rect,
            r,
            tint,
            blur,
            y,
        })
    }
    pub fn photo(&mut self, rect: Rect, r: f32, source: Rect, image: &Arc<g::RenderImage>) {
        self.push(Mark::Image {
            rect,
            r,
            source,
            image: image.clone(),
        })
    }
    pub fn drift(&mut self, line: Rect, bins: &[f32]) {
        self.push(Mark::Drift(line, bins.to_vec()))
    }
    pub fn line(&mut self, points: &[(f32, f32)], weight: f32, ink: Ink) {
        self.push(Mark::Stroke(points.to_vec(), weight, ink))
    }
    pub fn word(
        &mut self,
        rect: Rect,
        text: impl AsRef<str>,
        face: &'static str,
        pt: f32,
        weight: f32,
        color: Ink,
        align: g::TextAlign,
    ) {
        if rect.w < 2. || rect.h < 1. || text.as_ref().is_empty() {
            return;
        }
        let text = text
            .as_ref()
            .chars()
            .take(1024)
            .map(|ch| if ch.is_control() { ' ' } else { ch })
            .collect();
        self.push(Mark::Word {
            rect,
            text,
            face,
            pt,
            weight,
            color,
            align,
        })
    }
    pub fn left(&mut self, r: Rect, s: impl AsRef<str>, pt: f32, weight: f32, c: Ink) {
        self.word(r, s, TEXT, pt, weight, c, g::TextAlign::Left)
    }
    pub fn middle(&mut self, r: Rect, s: impl AsRef<str>, pt: f32, weight: f32, c: Ink) {
        self.word(r, s, TEXT, pt, weight, c, g::TextAlign::Center)
    }
    pub fn right(&mut self, r: Rect, s: impl AsRef<str>, pt: f32, weight: f32, c: Ink) {
        self.word(r, s, TEXT, pt, weight, c, g::TextAlign::Right)
    }
    pub fn icon(&mut self, r: Rect, s: &str, pt: f32, c: Ink) {
        let ch = s.chars().next().unwrap_or(' ');
        let face = if ch as u32 > 0xffff
            || matches!(
                ch,
                '☕' | '⚙' | '⚡' | '☀' | '★' | '☑' | '✦' | '✧' | '☾' | '🛡'
            ) {
            EMOJI
        } else if ('\u{2e80}'..='\u{9fff}').contains(&ch) {
            TEXT
        } else if ch.is_ascii() {
            LATIN
        } else {
            SYMBOL
        };
        self.word(
            r,
            s,
            face,
            pt,
            if face == TEXT { 700. } else { 500. },
            c,
            g::TextAlign::Center,
        )
    }
    pub fn magnifier(&mut self, r: Rect, c: Ink) {
        let d = r.w.min(r.h) * 0.35;
        self.edge(
            r.mid(d, d).moved(-d * 0.12, -d * 0.12),
            d / 2.,
            CLEAR,
            c,
            d * 0.125,
        );
        self.line(
            &[
                (r.cx() + d * 0.2, r.cy() + d * 0.2),
                (r.cx() + d * 0.65, r.cy() + d * 0.65),
            ],
            d * 0.13,
            c,
        )
    }
    pub fn paint(self, family: &'static str, window: &mut g::Window, cx: &mut g::App) {
        for (clip, op) in self.list {
            let render = |window: &mut g::Window| match op {
                Mark::Quad {
                    rect,
                    r,
                    a,
                    b,
                    deg,
                    line,
                    weight,
                } => {
                    if !rect.visible() {
                        return;
                    }
                    let bg: g::Background = if a == b {
                        rgba(a).into()
                    } else {
                        g::linear_gradient(
                            deg,
                            g::linear_color_stop(rgba(a), 0.),
                            g::linear_color_stop(rgba(b), 1.),
                        )
                    };
                    window.paint_quad(g::quad(
                        bounds(rect),
                        px(r.min(rect.w.min(rect.h) * 0.5)),
                        bg,
                        px(weight),
                        rgba(line),
                        Default::default(),
                    ));
                }
                Mark::Shadow {
                    rect,
                    r,
                    tint,
                    blur,
                    y,
                } => window.paint_drop_shadows(
                    bounds(rect),
                    px(r).into(),
                    &[g::BoxShadow {
                        color: rgba(tint).into(),
                        offset: point(px(0.), px(y)),
                        blur_radius: px(blur),
                        spread_radius: px(0.),
                        inset: false,
                    }],
                ),
                Mark::Image {
                    rect,
                    r,
                    source,
                    image,
                } => {
                    let _ = window.paint_image(
                        bounds(rect),
                        bounds(source),
                        px(r).into(),
                        image,
                        0,
                        false,
                    );
                }
                Mark::Drift(r, h) => {
                    if h.len() < 2 {
                        return;
                    }
                    let step = r.w / h.len() as f32;
                    let mut path = g::PathBuilder::fill();
                    let p = |x: f32, y: f32| point(px(x), px(y));
                    let baseline = r.y + 0.6;
                    path.move_to(p(r.x, baseline));
                    let mut prev = 0.;
                    for (i, &k) in h.iter().enumerate() {
                        let x = r.x + i as f32 * step;
                        let v = if k < 0.05 { 0. } else { k + 0.3 };
                        path.curve_to(
                            p(x + step * 0.5, baseline - (v + prev) * 0.5),
                            p(x, baseline - v),
                        );
                        prev = v;
                    }
                    path.line_to(p(r.right(), baseline));
                    path.close();
                    if let Ok(path) = path.build() {
                        window.paint_path(
                            path,
                            g::linear_gradient(
                                175.,
                                g::linear_color_stop(rgba(0xffffffff), 0.),
                                g::linear_color_stop(rgba(0xe6f6ffd5), 1.),
                            ),
                        );
                    }
                }
                Mark::Stroke(points, width, c) => {
                    let mut path = g::PathBuilder::stroke(px(width));
                    for (i, (x, y)) in points.iter().enumerate() {
                        let p = point(px(*x), px(*y));
                        if i == 0 {
                            path.move_to(p)
                        } else {
                            path.line_to(p)
                        }
                    }
                    if let Ok(path) = path.build() {
                        window.paint_path(path, rgba(c))
                    }
                }
                Mark::Paragraph(r, h, line) => {
                    let paint = |window: &mut g::Window| {
                        let _ = line.paint(
                            point(px(r.x), px(r.y)),
                            px(h),
                            g::TextAlign::Left,
                            None,
                            window,
                            cx,
                        );
                    };
                    window.with_content_mask(Some(g::ContentMask { bounds: bounds(r) }), paint)
                }
                Mark::Word {
                    rect: r,
                    text,
                    face,
                    pt,
                    weight,
                    color,
                    align,
                } => {
                    let mut font = g::font(if face == TEXT && weight < 690. {
                        family
                    } else {
                        face
                    });
                    font.weight = g::FontWeight(weight);
                    let shape = |s: &str| {
                        window.text_system().shape_line(
                            s.to_owned().into(),
                            px(pt),
                            &[g::TextRun {
                                len: s.len(),
                                font: font.clone(),
                                color: rgba(color).into(),
                                background_color: None,
                                underline: None,
                                strikethrough: None,
                            }],
                            None,
                        )
                    };
                    let mut line = shape(&text);
                    if line.width > px(r.w + 0.2) && text.chars().nth(1).is_some() {
                        let end = line.closest_index_for_x(px((r.w - pt * 1.12).max(0.)));
                        if let Some(s) = text.get(..end) {
                            line = shape(&format!("{s}…"))
                        }
                    }
                    let height = (pt * 1.43).ceil();
                    let paint = |window: &mut g::Window| {
                        let _ = line.paint(
                            point(px(r.x), px(r.cy() - height / 2.)),
                            px(height),
                            align,
                            Some(px(r.w)),
                            window,
                            cx,
                        );
                    };
                    if line.width > px(r.w + 1.) {
                        window.with_content_mask(Some(g::ContentMask { bounds: bounds(r) }), paint)
                    } else {
                        let mut f = paint;
                        f(window)
                    }
                }
            };
            if let Some(r) = clip {
                window.with_content_mask(Some(g::ContentMask { bounds: bounds(r) }), render)
            } else {
                render(window)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prefs::{ACCENTS, BASES};
    #[test]
    fn measured_semantics() {
        for base in 0..BASES.len() {
            for accent in 0..ACCENTS.len() {
                for dark in [false, true] {
                    let mut text = f32::MAX;
                    let mut outline = f32::MAX;
                    let mut focus = f32::MAX;
                    for strong in [false, true] {
                        for style in [Style::Lumen, Style::Elegant] {
                            let p = Palette::new(&Prefs {
                                base,
                                accent,
                                dark,
                                style,
                                contrast: strong,
                                ..Prefs::default()
                            });
                            for bg in [p.base, p.panel, p.raised, p.key, p.soft] {
                                for fg in [p.text, p.muted, p.warn, p.accent, p.good, p.bad] {
                                    text = text.min(contrast(bg, fg));
                                }
                                focus = focus.min(contrast(bg, p.focus));
                                outline = outline.min(contrast(bg, p.outline));
                            }
                            for bg in [p.key, p.raised] {
                                text = text.min(contrast(mix(bg, WHITE, 0.044), p.text))
                            }
                            for bg in [
                                mix(p.panel, p.focus, 13. / 255.),
                                mix(p.base, p.text, 0.055),
                            ] {
                                for fg in [p.text, p.muted, p.accent] {
                                    text = text.min(contrast(bg, fg));
                                }
                            }
                            text = text.min(contrast(p.selected, p.on));
                        }
                    }
                    let stats = serde_json::json!({"base":base,"accent":accent,"dark":dark,"text":text,"outline":outline,"focus":focus});
                    println!("ZHISEM {stats}");
                    assert!(text >= 4.5 && outline >= 3. && focus >= 3., "{stats}");
                }
            }
        }
    }
    #[test]
    fn matrix() {
        let mut p = Prefs::default();
        for base in 0..7 {
            for accent in 0..8 {
                for dark in [false, true] {
                    for strong in [false, true] {
                        p.base = base;
                        p.accent = accent;
                        p.dark = dark;
                        p.contrast = strong;
                        let c = Palette::new(&p);
                        for bg in [c.base, c.panel, c.key, c.raised] {
                            for fg in [c.text, c.muted, c.accent, c.warn, c.good, c.bad] {
                                assert!(
                                    contrast(bg, fg) >= 4.5,
                                    "{base}/{accent}/{dark}/{strong}: {fg:x}/{bg:x}"
                                )
                            }
                        }
                        assert!(contrast(c.selected, c.on) >= 4.5)
                    }
                }
            }
        }
    }
}
/// The CEF callback has already decoded the untrusted favicon in Chromium.
/// Bound the brokered, re-encoded PNG independently before allocating in GPUI.
pub fn icon_png(value: &str) -> Option<Arc<g::RenderImage>> {
    use base64::Engine;
    if value.is_empty() || value.len() > 87_384 {
        return None;
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(value)
        .ok()?;
    if bytes.len() > 65_536 {
        return None;
    }
    let (w, h) =
        image::ImageReader::with_format(std::io::Cursor::new(&bytes), image::ImageFormat::Png)
            .into_dimensions()
            .ok()?;
    if !(1..=128).contains(&w) || !(1..=128).contains(&h) {
        return None;
    }
    let mut reader =
        image::ImageReader::with_format(std::io::Cursor::new(&bytes), image::ImageFormat::Png);
    let mut limit = image::Limits::default();
    limit.max_alloc = Some(512 * 1024);
    limit.max_image_width = Some(128);
    limit.max_image_height = Some(128);
    reader.limits(limit);
    let icon = reader.decode().ok()?;
    Some(raster(icon.thumbnail(36, 36).to_rgba8()))
}
#[derive(Default)]
pub struct PageArt {
    icons: std::collections::HashMap<u64, (zhi_intelligence::Target, Arc<g::RenderImage>)>,
    retired: Vec<Arc<g::RenderImage>>,
}
impl PageArt {
    pub fn get(&self, t: &crate::model::Tab) -> Option<&Arc<g::RenderImage>> {
        self.icons
            .get(&t.id)
            .filter(|(v, _)| v.document == t.act.doc && v.environment == t.environment)
            .map(|(_, a)| a)
    }
    pub fn release(&mut self, id: u64) {
        if let Some((_, old)) = self.icons.remove(&id) {
            self.retired.push(old)
        }
    }
    pub fn install(&mut self, t: zhi_intelligence::Target, png: &str) {
        let Some(icon) = icon_png(png) else { return };
        self.release(t.tab);
        if self.icons.len() >= 256
            && let Some(id) = self.icons.keys().copied().min()
        {
            self.release(id)
        }
        self.icons.insert(t.tab, (t, icon));
    }
    pub fn drain(&mut self, cx: &mut g::App, w: &mut g::Window) {
        for i in self.retired.drain(..) {
            cx.drop_image(i, Some(w))
        }
    }
}
