//! Selectable native paragraphs. A panel keeps its shaped text until either
//! the displayed text or typography changes. All positions are UTF-8 bytes.
use crate::{
    geometry::{Rect, rect},
    paint::{Ink, Palette, mix},
    panel::{Row, Tone},
    prefs::{CODE_FONTS, FONTS, Prefs},
    shell::{Cx, Shell},
    ui::{Intent, Layer, Plane},
};
use gpui::{self as g, TextRun, Window, WrappedLine, px, rgba};
use std::{ops::Range, rc::Rc};
use unicode_segmentation::UnicodeSegmentation;
mod markup;
mod select;
use markup::{Face, Inline, Kind, Part};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Paragraph,
    Article,
    Markdown,
    Table,
}
#[derive(Clone, Copy, PartialEq)]
struct Type {
    width: f32,
    font: &'static str,
    code: &'static str,
    pt: f32,
    height: f32,
    text: Ink,
    background: Ink,
    accent: Ink,
    rule: Ink,
    shade: Ink,
    mode: Mode,
}
impl Type {
    fn new(mode: Mode, tone: Tone, width: f32, p: Palette, s: &Prefs) -> Self {
        let pt = if p.lumen { 14.0 } else { 13.8 };
        let mut out = Self {
            mode,
            width,
            font: p.family,
            code: CODE_FONTS[s.code_font],
            pt,
            height: (pt * 1.67).ceil(),
            text: tone.ink(p),
            background: p.panel,
            accent: p.accent,
            rule: p.line,
            shade: p.key,
        };
        if mode == Mode::Article {
            let theme = if p.strong { 0 } else { s.reader_tint };
            let (paper, ink) = match theme {
                1 => (0xfaf8f2ff, 0x26241dff),
                2 => (0xe2ece3ff, 0x173228ff),
                3 => (0x20222aff, 0xe2e3eaff),
                _ => (p.panel, p.text),
            };
            out.background = paper;
            out.text = ink;
            out.font = FONTS[s.reader_font];
            out.width = width.min(s.reader_width as f32);
            out.pt = s.reader_size as f32;
            out.height = (out.pt * s.line_height as f32 / 100.).ceil();
        }
        out
    }
}
struct Band {
    rect: Rect,
    offset: usize,
    flow: Rc<WrappedLine>,
    range: Range<usize>,
    base: f32,
    end: f32,
}
impl Band {
    fn boundary(&self, byte: usize) -> f32 {
        if byte <= self.range.start {
            return 0.;
        }
        if byte >= self.range.end {
            return self.end - self.base;
        }
        f32::from(self.flow.unwrapped_layout.x_for_index(byte - self.offset)) - self.base
    }
    fn byte(&self, x: f32) -> usize {
        if x <= 0. {
            return self.range.start;
        }
        if x >= self.end - self.base {
            return self.range.end;
        }
        let byte = self
            .flow
            .unwrapped_layout
            .closest_index_for_x(px(x + self.base));
        let text: &str = self.flow.text.as_ref();
        let byte = text.floor_char_boundary(byte.min(text.len()));
        (byte + self.offset).clamp(self.range.start, self.range.end)
    }
}
struct Segment {
    rect: Rect,
    height: f32,
    line: Rc<WrappedLine>,
}
struct Block {
    kind: Kind,
    rect: Rect,
    columns: usize,
    shapes: Vec<Segment>,
    bands: Vec<Band>,
}
struct Group {
    style: Type,
    raw: String,
    content: String,
    height: f32,
    parts: Vec<Block>,
}
fn fit_line(
    line: &Inline,
    kind: Kind,
    typ: Type,
    width: f32,
    w: &Window,
) -> (Rc<WrappedLine>, f32) {
    let heading = match kind {
        Kind::Heading(1) => 1.42,
        Kind::Heading(2) => 1.25,
        Kind::Heading(_) => 1.1,
        _ => 1.,
    };
    let pt = if kind == Kind::Code {
        typ.pt.min(14.)
    } else {
        typ.pt * heading
    };
    let row_height = if kind == Kind::Gap {
        typ.height * 0.6
    } else {
        (typ.height * heading).ceil()
    };
    let runs = line
        .runs
        .iter()
        .map(|(r, face)| {
            let mono = kind == Kind::Code || *face == Face::Mono;
            let bold = *face == Face::Bold || matches!(kind, Kind::Heading(_) | Kind::Header);
            let mut font = g::font(if mono { typ.code } else { typ.font });
            font.weight = g::FontWeight(if bold {
                650.
            } else if mono {
                480.
            } else {
                420.
            });
            let ink = if *face == Face::Mono || kind == Kind::Quote {
                typ.accent
            } else {
                typ.text
            };
            TextRun {
                len: r.len(),
                font,
                color: rgba(ink).into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            }
        })
        .collect::<Vec<_>>();
    let wrapped = w
        .text_system()
        .shape_text(
            line.text.clone().into(),
            px(pt),
            &runs,
            Some(px(width.max(18.))),
            None,
        )
        .ok()
        .and_then(|a| a.into_iter().next())
        .unwrap_or_default();
    (Rc::new(wrapped), row_height)
}
impl Group {
    fn new(style: Type, raw: String, w: &Window) -> Self {
        let mut group = Self {
            style,
            content: String::new(),
            height: 0.,
            parts: vec![],
            raw,
        };
        let parts = markup::parse(style.mode, &group.raw, style.width);
        let mut y = if style.mode == Mode::Article { 14. } else { 2. };
        for Part { kind, columns } in parts {
            let n = columns.len().max(1);
            if !group.parts.is_empty() {
                group.content.push('\n')
            }
            let inset = match kind {
                Kind::Header | Kind::Cell => 7.,
                Kind::Quote => 14.,
                Kind::List | Kind::Code => 10.,
                _ if style.mode == Mode::Article => 16.,
                _ => 4.,
            };
            let top = match kind {
                Kind::Header | Kind::Cell => 5.,
                Kind::Heading(_) => 6.,
                Kind::Quote => 4.,
                Kind::Code => 1.,
                _ => 0.,
            };
            let extra = if style.mode == Mode::Article && kind != Kind::Gap {
                style.height * 0.28
            } else {
                0.
            };
            let cw = style.width / n as f32;
            let mut h = 0f32;
            let mut bands = vec![];
            let mut shapes = vec![];
            for (i, col) in columns.into_iter().enumerate() {
                if i > 0 {
                    group.content.push('\t')
                }
                let offset = group.content.len();
                group.content.push_str(&col.text);
                let x = i as f32 * cw + inset;
                let width = (cw - 2. * inset).max(18.);
                let (line, rh) = fit_line(&col, kind, style, width, w);
                let mut a = 0;
                let mut base = 0.;
                let mut row = 0;
                let mut band = |end: usize, right: f32| {
                    if end < a || end > col.text.len() || !col.text.is_char_boundary(end) {
                        return;
                    }
                    bands.push(Band {
                        rect: rect(x, y + top + row as f32 * rh, width, rh),
                        offset,
                        flow: line.clone(),
                        range: offset + a..offset + end,
                        base,
                        end: right,
                    });
                    row += 1;
                    a = end;
                    base = right
                };
                for b in line.wrap_boundaries() {
                    if let Some(glyph) = line
                        .unwrapped_layout
                        .runs
                        .get(b.run_ix)
                        .and_then(|run| run.glyphs.get(b.glyph_ix))
                    {
                        band(glyph.index, glyph.position.x.into())
                    }
                }
                band(col.text.len(), line.unwrapped_layout.width.into());
                let extent = rh * row as f32;
                h = h.max(extent);
                if kind != Kind::Gap {
                    shapes.push(Segment {
                        rect: rect(x, y + top, width, extent),
                        height: rh,
                        line,
                    })
                }
            }
            let height = h + 2. * top;
            group.parts.push(Block {
                kind,
                rect: rect(0., y, style.width, height),
                columns: n,
                shapes,
                bands,
            });
            y += height + extra
        }
        group.height = y + if style.mode == Mode::Article { 12. } else { 2. };
        group
    }
}
/// A single user-provided file, long webpage or response should never produce
/// a million glyphs on the first frame. Each page breaks at a paragraph or a
/// whole grapheme, while exports and "copy all" retain the source.
fn pages(text: &str) -> Vec<Range<usize>> {
    if text.len() <= 12_288 && text.lines().take(321).count() <= 320 {
        return std::iter::once(0..text.len()).collect();
    }
    let mut out = vec![];
    let mut start = 0;
    while start < text.len() {
        let limit = text.floor_char_boundary((start + 12_288).min(text.len()));
        let page = &text[start..limit];
        let hard_break = page.match_indices('\n').nth(319).map(|(i, _)| i + 1);
        let mut end = if let Some(i) = hard_break {
            start + i
        } else if limit == text.len() {
            limit
        } else if let Some(i) = page.rfind('\n').filter(|&i| i > page.len() / 2) {
            start + i + 1
        } else {
            start
                + page
                    .grapheme_indices(true)
                    .next_back()
                    .map_or(page.len(), |(i, _)| i)
        };
        if end <= start {
            end = limit
        }
        out.push(start..end);
        start = end
    }
    out
}
#[derive(Default, Clone)]
pub struct Board {
    cache: Vec<Rc<Group>>,
    positions: Vec<usize>,
    starts: Vec<usize>,
    length: usize,
    visible: Vec<(usize, Rect)>,
    clip: Rect,
    anchor: Option<usize>,
    cursor: usize,
    drag: bool,
    keyboard: bool,
    pointer: Option<(f32, f32)>,
    reading: Option<(usize, usize)>,
}
impl Board {
    pub fn progress(&self, in_page: f32) -> f32 {
        let (n, total) = self.reading.unwrap_or((0, 1));
        ((n as f32 + in_page) / total as f32).clamp(0., 1.)
    }
    pub fn page_positions(&self) -> Vec<usize> {
        self.positions.clone()
    }
    pub fn set_page_positions(&mut self, pages: Vec<usize>) {
        self.positions = pages
    }
    pub fn compose(
        &mut self,
        rows: Vec<Row>,
        width: f32,
        p: Palette,
        prefs: &Prefs,
        w: &Window,
    ) -> Vec<Row> {
        let mut out = Vec::with_capacity(rows.len());
        self.reading = None;
        self.visible.clear();
        self.starts.clear();
        self.length = 0;
        let mut index = 0;
        let mut dirty = false;
        for item in rows {
            let (text, tone, mode) = match item {
                Row::Text(s, t) => (s, t, Mode::Paragraph),
                Row::Article(s, mode) => (s, Tone::Normal, mode),
                other => {
                    out.push(other);
                    continue;
                }
            };
            let style = Type::new(mode, tone, (width - 33.).max(82.), p, prefs);
            let pages = pages(&text);
            if index >= self.positions.len() {
                self.positions.push(0)
            }
            let page = self.positions[index].min(pages.len() - 1);
            self.positions[index] = page;
            if mode == Mode::Article {
                self.reading = Some((page, pages.len()))
            }
            let raw = &text[pages[page].clone()];
            if self
                .cache
                .get(index)
                .is_none_or(|old| old.style != style || old.raw != raw)
            {
                let next = Rc::new(Group::new(style, raw.to_owned(), w));
                if index == self.cache.len() {
                    self.cache.push(next)
                } else {
                    self.cache[index] = next
                }
                dirty = true
            }
            let group = &self.cache[index];
            self.starts.push(self.length);
            self.length += group.content.len() + 1;
            let navigation = || {
                let mut buttons = vec![];
                if page > 0 {
                    buttons.push(("上一段".into(), Intent::Passage(index, page - 1), false))
                }
                buttons.push((
                    format!("{} / {}", page + 1, pages.len()),
                    Intent::Passage(index, page),
                    true,
                ));
                if page + 1 < pages.len() {
                    buttons.push(("下一段".into(), Intent::Passage(index, page + 1), false))
                }
                Row::Keys(buttons)
            };
            if pages.len() > 1 {
                out.push(navigation())
            }
            out.push(Row::Run(index, group.height));
            if pages.len() > 1 {
                out.push(navigation())
            }
            index += 1;
        }
        if index != self.cache.len() {
            dirty = true
        }
        self.cache.truncate(index);
        self.positions.truncate(index);
        self.length = self.length.saturating_sub(1);
        if dirty {
            self.clear()
        }
        out
    }
    pub fn draw(&mut self, l: &mut Plane, index: usize, r: Rect, clip: Rect, p: Palette) {
        let Some(group) = self.cache.get(index) else {
            return;
        };
        let style = group.style;
        let origin = r.mid(style.width, r.h);
        let area = origin.intersect(clip);
        if !area.visible() {
            return;
        }
        self.clip = clip;
        self.visible.push((index, origin));
        let before = l.art.mask(Some(area));
        if style.mode == Mode::Article {
            l.art.box_(origin, p.radius * 0.85, style.background)
        }
        let a = self.selection();
        let offset = self.starts[index];
        let parts = &group.parts;
        for line in parts
            .iter()
            .skip(parts.partition_point(|v| v.rect.bottom() + origin.y < area.y))
        {
            let bounds = line.rect.moved(origin.x, origin.y);
            if bounds.y >= area.bottom() {
                break;
            }
            match line.kind {
                Kind::Quote => {
                    l.art.box_(bounds, 1., style.shade);
                    l.art.box_(bounds.left(2.5), 1.25, style.accent)
                }
                Kind::Code => l.art.box_(bounds, 0., style.shade),
                Kind::Header | Kind::Cell => {
                    l.art.edge(
                        bounds,
                        0.,
                        if line.kind == Kind::Header {
                            style.shade
                        } else {
                            style.background
                        },
                        style.rule,
                        0.7,
                    );
                    for n in 1..line.columns {
                        l.art.box_(
                            bounds
                                .skip(bounds.w * n as f32 / line.columns as f32)
                                .left(1.),
                            0.,
                            style.rule,
                        )
                    }
                }
                _ => {}
            }
            if let Some(sel) = &a {
                for band in &line.bands {
                    let b = band.rect.moved(origin.x, origin.y);
                    if !b.intersect(area).visible() {
                        continue;
                    }
                    let from = band.range.start + offset;
                    let to = band.range.end + offset;
                    if sel.start < to && sel.end > from {
                        let x = band.boundary(sel.start.saturating_sub(offset));
                        let z = band.boundary(sel.end.saturating_sub(offset));
                        let extra = if sel.end > to { 2. } else { 0. };
                        l.art.box_(
                            b.skip(x).left((z - x + extra).max(1.)),
                            1.,
                            mix(
                                style.background,
                                style.text,
                                if p.strong { 0.23 } else { 0.17 },
                            ),
                        )
                    }
                }
            }
            for seg in &line.shapes {
                let b = seg.rect.moved(origin.x, origin.y);
                if b.intersect(area).visible() {
                    l.art.paragraph(b, seg.height, seg.line.clone())
                }
            }
        }
        l.art.mask(before);
        // The parent owns pointer dispatch. Its accessibility node exposes
        // only the text currently visible in that panel.
        let readable = group
            .parts
            .iter()
            .filter(|v| v.rect.moved(origin.x, origin.y).intersect(area).visible())
            .flat_map(|v| v.bands.iter())
            .filter(|b| b.rect.moved(origin.x, origin.y).intersect(area).visible())
            .filter_map(|b| group.content.get(b.range.clone()))
            .collect::<Vec<_>>()
            .join(" ");
        l.hit(area, Intent::Paragraph(index), readable);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_all_source_on_page_boundaries() {
        for s in [
            "技术 e\u{301}👩‍💻🇨🇳".repeat(2200),
            "第 2 行\n".repeat(1800),
            "a".repeat(1048576),
        ] {
            let p = pages(&s);
            assert!(p.len() > 2);
            assert_eq!(p.iter().map(|r| &s[r.clone()]).collect::<String>(), s);
            assert!(p.iter().all(|r| r.len() <= 12288))
        }
        assert_eq!(pages(""), vec![0..0])
    }
}
