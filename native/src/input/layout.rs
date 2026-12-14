//! Shape once per content / font / wrap change. Selection, keyboard movement,
//! hit tests, TSF/IME rectangles and painting use the same byte-indexed rows.
use super::*;
use gpui::{TextStyle, WrappedLine};
use std::rc::Rc;

#[derive(Clone)]
struct Row {
    interval: Range<usize>,
    base: Pixels,
    width: Pixels,
    paragraph: usize,
    ordinal: usize,
}
pub(super) struct Flow {
    lines: Vec<WrappedLine>,
    rows: Vec<Row>,
    version: u64,
    width: Pixels,
    style: TextStyle,
    height: Pixels,
    marked: Option<Range<usize>>,
    empty: bool,
}
fn shaped(input: &TextInput, width: Pixels, window: &Window) -> Rc<Flow> {
    let style = window.text_style();
    let height = window.line_height();
    if let Some(old) = &input.last_layout
        && old.version == input.version
        && old.width == width
        && old.style == style
        && old.height == height
        && old.marked == input.marked_range
    {
        return old.clone();
    }
    let empty = input.content.is_empty();
    let (text, color) = if empty {
        (
            input.placeholder.clone(),
            gpui::Hsla {
                a: 0.94,
                ..style.color
            },
        )
    } else if input.masked {
        (
            "*".repeat(input.content.chars().count()).into(),
            style.color,
        )
    } else {
        (input.content.clone(), style.color)
    };
    let whole = TextRun {
        len: text.len(),
        font: style.font(),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let runs = if let Some(m) = &input.marked_range
        && !empty
        && !input.masked
        && m.end <= text.len()
    {
        vec![
            TextRun {
                len: m.start,
                ..whole.clone()
            },
            TextRun {
                len: m.len(),
                underline: Some(UnderlineStyle {
                    color: Some(color),
                    thickness: px(1.),
                    wavy: false,
                }),
                ..whole.clone()
            },
            TextRun {
                len: text.len() - m.end,
                ..whole
            },
        ]
    } else {
        vec![whole]
    };
    let wrap = input.multiline.then(|| (width - px(6.)).max(px(20.)));
    let shaped = window
        .text_system()
        .shape_text(
            text,
            style.font_size.to_pixels(window.rem_size()),
            &runs,
            wrap,
            None,
        )
        .unwrap_or_default();
    let mut lines: Vec<_> = shaped.into_iter().collect();
    if lines.is_empty() {
        lines.push(WrappedLine::default())
    }
    let mut rows = vec![];
    let mut absolute = 0;
    for (i, line) in lines.iter().enumerate() {
        let mut start = absolute;
        let mut base = px(0.);
        let mut n = 0;
        for b in line.wrap_boundaries() {
            let glyph = &line.unwrapped_layout.runs[b.run_ix].glyphs[b.glyph_ix];
            let end = absolute + glyph.index;
            if end > start && glyph.index <= line.len() && line.text.is_char_boundary(glyph.index) {
                rows.push(Row {
                    interval: start..end,
                    base,
                    width: (glyph.position.x - base).max(px(0.)),
                    paragraph: i,
                    ordinal: n,
                });
                start = end;
                base = glyph.position.x;
                n += 1;
            }
        }
        rows.push(Row {
            interval: start..absolute + line.len(),
            base,
            width: (line.unwrapped_layout.width - base).max(px(0.)),
            paragraph: i,
            ordinal: n,
        });
        absolute += line.len() + 1
    }
    Rc::new(Flow {
        lines,
        rows,
        version: input.version,
        width,
        style,
        height,
        marked: input.marked_range.clone(),
        empty,
    })
}
impl Flow {
    pub(super) fn current(&self, input: &TextInput) -> bool {
        self.version == input.version
    }
    pub(super) fn row_count(&self) -> usize {
        self.rows.len()
    }
    pub(super) fn start(&self, n: usize) -> usize {
        self.rows[n].interval.start
    }
    pub(super) fn end(&self, n: usize) -> usize {
        self.rows[n].interval.end
    }
    pub(super) fn for_offset(&self, byte: usize) -> usize {
        self.rows
            .partition_point(|r| r.interval.start <= byte)
            .saturating_sub(1)
    }
    fn relative_start(&self, index: usize) -> usize {
        let row = &self.rows[index];
        self.rows[index - row.ordinal].interval.start
    }
    pub(super) fn at(&self, index: usize, pos: usize) -> Pixels {
        let row = &self.rows[index];
        if self.empty || pos <= row.interval.start {
            return px(0.);
        }
        if pos >= row.interval.end {
            return row.width;
        }
        self.lines[row.paragraph]
            .unwrapped_layout
            .x_for_index(pos - self.relative_start(index))
            - row.base
    }
    pub(super) fn closest(&self, index: usize, x: Pixels) -> usize {
        if self.empty {
            return 0;
        }
        let row = &self.rows[index];
        if x <= px(0.) {
            return row.interval.start;
        }
        if x >= row.width {
            return row.interval.end;
        }
        let line = &self.lines[row.paragraph].unwrapped_layout;
        let ix = line.closest_index_for_x(x + row.base);
        (self.relative_start(index) + ix).clamp(row.interval.start, row.interval.end)
    }
    fn y(&self, n: usize) -> Pixels {
        self.height * n as f32
    }
    pub(super) fn row_at(&self, dy: Pixels) -> usize {
        ((dy / self.height).floor() as usize).min(self.rows.len() - 1)
    }
    pub(super) fn row_height(&self) -> Pixels {
        self.height
    }
    pub(super) fn page(&self, b: Bounds<Pixels>) -> usize {
        ((b.size.height / self.height).floor() as usize).max(1)
    }
    pub(super) fn max_scroll(&self, b: Bounds<Pixels>) -> Pixels {
        (self.y(self.rows.len()) - b.size.height).max(px(0.))
    }
    pub(super) fn rect(
        &self,
        b: Bounds<Pixels>,
        offset: Pixels,
        scroll: Pixels,
        n: usize,
        a: usize,
        z: usize,
    ) -> Bounds<Pixels> {
        let x = self.at(n, a).max(px(0.));
        let end = self.at(n, z);
        let extra = if z > self.rows[n].interval.end {
            px(3.)
        } else {
            px(0.)
        };
        Bounds::new(
            point(b.left() + x - offset, b.top() + self.y(n) - scroll),
            size((end - x + extra).max(px(1.5)), self.height),
        )
    }
}

pub(super) struct PrepaintState {
    flow: Rc<Flow>,
    offset: Pixels,
    scroll: Pixels,
    range: Range<usize>,
    cursor: usize,
    cursor_line: usize,
}
pub(super) fn plan(input: &TextInput, b: Bounds<Pixels>, window: &Window) -> PrepaintState {
    let flow = shaped(input, b.size.width, window);
    let cursor = input.visual(input.cursor_offset());
    let line = input
        .affinity
        .filter(|&i| i < flow.row_count() && flow.end(i) == cursor)
        .unwrap_or_else(|| flow.for_offset(cursor));
    let range = input.visual(input.selected_range.start)..input.visual(input.selected_range.end);
    let reveal = input.reveal
        || input
            .last_layout
            .as_ref()
            .is_none_or(|a| !Rc::ptr_eq(a, &flow))
        || input.last_bounds.is_none_or(|v| v.size != b.size);
    let mut scroll = if input.multiline {
        input.scroll.min(flow.max_scroll(b)).max(px(0.))
    } else {
        px(0.)
    };
    let offset = if input.multiline {
        if reveal {
            let y = flow.y(line);
            scroll = scroll
                .max(y + flow.height - b.size.height)
                .min(y)
                .min(flow.max_scroll(b))
                .max(px(0.))
        }
        px(0.)
    } else {
        let at = flow.at(line, cursor);
        let cap = (flow.rows[line].width - b.size.width + px(5.)).max(px(0.));
        input
            .offset
            .min(at)
            .max(at - b.size.width + px(5.))
            .max(px(0.))
            .min(cap)
    };
    PrepaintState {
        flow,
        offset,
        scroll,
        range,
        cursor,
        cursor_line: line,
    }
}
pub(super) fn draw(
    input: &Entity<TextInput>,
    b: Bounds<Pixels>,
    drawing: &PrepaintState,
    w: &mut Window,
    cx: &mut App,
) {
    let focused = input.read(cx).focus_handle.is_focused(w);
    let f = &drawing.flow;
    let scroll = drawing.scroll;
    let offset = drawing.offset;
    w.with_content_mask(Some(gpui::ContentMask { bounds: b }), |w| {
        let first = f.row_at(scroll);
        let last = f.row_at(scroll + b.size.height);
        if focused && !drawing.range.is_empty() {
            for n in first..=last {
                let row = &f.rows[n];
                let r = &drawing.range;
                if r.end > row.interval.start && r.start <= row.interval.end {
                    let rect = f.rect(b, offset, scroll, n, r.start.max(row.interval.start), r.end);
                    w.paint_quad(fill(rect, rgba(0x5fa3ffa0)));
                }
            }
        }
        let mut prior = None;
        for n in first..=last {
            let row = &f.rows[n];
            if prior == Some(row.paragraph) {
                continue;
            }
            prior = Some(row.paragraph);
            let top = b.top() + f.y(n - row.ordinal) - scroll;
            let _ = f.lines[row.paragraph].paint(
                point(b.left() - offset, top),
                f.height,
                gpui::TextAlign::Left,
                None,
                w,
                cx,
            );
        }
        if focused && drawing.range.is_empty() {
            let n = drawing.cursor_line;
            let r = f.rect(b, offset, scroll, n, drawing.cursor, drawing.cursor);
            w.paint_quad(fill(r, f.style.color));
        }
        let max = f.max_scroll(b);
        // A single line can be fractionally taller than the pixel-snapped
        // text box. It never has a vertical scroll range or a scrollbar.
        if f.row_count() > 1 && max > px(0.5) {
            let length = (b.size.height / (b.size.height + max) * b.size.height).max(px(6.));
            let top = b.top() + scroll / max * (b.size.height - length);
            w.paint_quad(fill(
                Bounds::new(point(b.right() - px(2.), top), size(px(2.), length)),
                rgba(0x7496bfbc),
            ))
        }
    });
    input.update(cx, |input, _| {
        input.offset = offset;
        input.scroll = scroll;
        input.reveal = false;
        input.last_layout = Some(f.clone());
        input.last_bounds = Some(b);
    })
}
