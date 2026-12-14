use super::*;
pub(super) fn normalize(input: &str, multi: bool) -> String {
    let mut out = String::with_capacity(input.len());
    let mut last_cr = false;
    for ch in input.chars() {
        if ch == '\n' && last_cr {
            last_cr = false;
            continue;
        }
        last_cr = ch == '\r';
        match ch {
            '\r' | '\n' | '\u{2028}' | '\u{2029}' => out.push(if multi { '\n' } else { ' ' }),
            '\t' => out.push(' '),
            '\0' => {}
            c => out.push(c),
        }
    }
    out
}
fn snap(s: &str, idx: usize) -> usize {
    if idx >= s.len() {
        return s.len();
    }
    let mut i = idx;
    while !s.is_char_boundary(i) {
        i = i.saturating_sub(1)
    }
    if matches!(
        GraphemeCursor::new(i, s.len(), true).is_boundary(s, 0),
        Ok(true)
    ) {
        return i;
    }
    s[..]
        .grapheme_indices(true)
        .take_while(|(n, _)| *n <= i)
        .last()
        .map_or(0, |(n, _)| n)
}
fn word(s: &str, p: usize) -> Range<usize> {
    s.split_word_bound_indices()
        .find_map(|(i, t)| (p < i + t.len()).then_some(i..i + t.len()))
        .unwrap_or_else(|| {
            s.split_word_bound_indices()
                .next_back()
                .map_or(0..0, |(i, t)| i..i + t.len())
        })
}
impl TextInput {
    pub(super) fn current_line(&self) -> Option<usize> {
        let flow = self.last_layout.as_ref().filter(|v| v.current(self))?;
        let at = self.visual(self.cursor_offset());
        Some(
            self.affinity
                .filter(|&i| i < flow.row_count() && flow.end(i) == at)
                .unwrap_or_else(|| flow.for_offset(at)),
        )
    }
    pub(super) fn visual(&self, byte: usize) -> usize {
        if self.masked {
            self.content[..byte].chars().count()
        } else {
            byte
        }
    }
    pub(super) fn byte_at(&self, pos: usize) -> usize {
        let ix = if self.masked {
            self.content
                .char_indices()
                .nth(pos)
                .map_or(self.content.len(), |v| v.0)
        } else {
            pos
        };
        snap(&self.content, ix)
    }
    pub(super) fn select_word(&mut self, pos: usize, window: &Window, cx: &mut Context<Self>) {
        let range = word(&self.content, pos);
        self.move_to(range.start, window, cx);
        self.select_to(range.end, window, cx)
    }
    pub(super) fn home_end(
        &mut self,
        end: bool,
        shift: bool,
        whole: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let row = self.current_line().filter(|_| self.multiline && !whole);
        let destination = if let (Some(line), Some(layout)) = (row, &self.last_layout) {
            self.byte_at(if end {
                layout.end(line)
            } else {
                layout.start(line)
            })
        } else if end {
            self.content.len()
        } else {
            0
        };
        if shift {
            self.select_to(destination, window, cx)
        } else {
            self.move_to(destination, window, cx)
        }
        if end {
            self.affinity = row
        }
    }
    pub fn nav_key(
        &mut self,
        key: &str,
        shift: bool,
        ctrl: bool,
        alt: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.composing() || alt {
            return false;
        }
        if matches!(key, "home" | "end") {
            self.home_end(key == "end", shift, ctrl, window, cx);
            return true;
        }
        if ctrl && matches!(key, "left" | "right" | "backspace" | "delete") {
            let old = self.cursor_offset();
            let next = if matches!(key, "left" | "backspace") {
                self.content[..old]
                    .split_word_bound_indices()
                    .rev()
                    .find(|(_, v)| !v.trim().is_empty())
                    .map_or(0, |(idx, _)| idx)
            } else {
                let mut moved = false;
                let mut pos = old;
                for (index, text) in self.content[old..].split_word_bound_indices() {
                    if moved && !text.trim().is_empty() {
                        break;
                    }
                    if !text.trim().is_empty() {
                        moved = true
                    }
                    pos = old + index + text.len();
                }
                pos
            };
            if matches!(key, "backspace" | "delete") {
                if self.selected_range.is_empty() {
                    self.select_to(next, window, cx)
                }
                self.replace_text_in_range(None, "", window, cx)
            } else if shift {
                self.select_to(next, window, cx)
            } else {
                self.move_to(next, window, cx)
            }
            return true;
        }
        if !self.multiline {
            return false;
        }
        if !ctrl && matches!(key, "up" | "down" | "pageup" | "pagedown") {
            let (Some(flow), Some(bounds), Some(line)) =
                (&self.last_layout, self.last_bounds, self.current_line())
            else {
                return true;
            };
            let distance = if key.starts_with("page") {
                flow.page(bounds)
            } else {
                1
            };
            let x = self
                .goal
                .unwrap_or_else(|| flow.at(line, self.cursor_offset()));
            let up = key.ends_with("up");
            let target = if up {
                line.saturating_sub(distance)
            } else {
                (line + distance).min(flow.row_count() - 1)
            };
            let next = if target == line {
                if up { 0 } else { self.content.len() }
            } else {
                self.byte_at(flow.closest(target, x))
            };
            if shift {
                self.select_to(next, window, cx)
            } else {
                self.move_to(next, window, cx)
            }
            self.goal = Some(x);
            self.affinity = Some(target);
            return true;
        }
        if key == "enter" && !ctrl && (!self.enter_submits || shift) {
            self.replace_text_in_range(None, "\n", window, cx);
            return true;
        }
        false
    }
    pub fn scroll_content(&mut self, delta: f32, cx: &mut Context<Self>) -> bool {
        if !self.multiline || self.is_selecting {
            return false;
        }
        let (Some(layout), Some(bounds)) = (&self.last_layout, self.last_bounds) else {
            return false;
        };
        let next = (self.scroll - px(delta))
            .min(layout.max_scroll(bounds))
            .max(px(0.));
        if next == self.scroll {
            return false;
        }
        self.scroll = next;
        self.reveal = false;
        cx.notify();
        true
    }
    pub(super) fn hit_text(&self, p: Point<Pixels>) -> usize {
        let (Some(flow), Some(bounds)) = (&self.last_layout, self.last_bounds) else {
            return self.cursor_offset();
        };
        if self.content.is_empty() {
            return 0;
        }
        if !flow.current(self) {
            return self.cursor_offset();
        }
        let row = flow.row_at(p.y - bounds.top() + self.scroll);
        self.byte_at(flow.closest(row, p.x - bounds.left() + self.offset))
    }
    pub(super) fn ime_rects(
        &self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
    ) -> Vec<Bounds<Pixels>> {
        let Some(f) = self.last_layout.as_ref().filter(|v| v.current(self)) else {
            return vec![];
        };
        let a = self.visual(range.start);
        let z = self.visual(range.end);
        let start = if a == z && self.cursor_offset() == range.start {
            self.current_line().unwrap_or_else(|| f.for_offset(a))
        } else {
            f.for_offset(a)
        };
        let end = if a == z {
            start
        } else {
            f.for_offset(z).max(start)
        };
        let first = f.row_at(self.scroll);
        let last = f.row_at(self.scroll + bounds.size.height);
        let mut answer = Vec::new();
        for line in start.max(first)..=end.min(last) {
            let mut visible = f.rect(
                bounds,
                self.offset,
                self.scroll,
                line,
                a.max(f.start(line)),
                z,
            );
            let width = visible.size.width;
            visible.origin.x = visible
                .left()
                .clamp(bounds.left(), (bounds.right() - px(1.)).max(bounds.left()));
            visible.origin.y = visible
                .top()
                .clamp(bounds.top(), (bounds.bottom() - px(1.)).max(bounds.top()));
            visible.size.width = width.min(bounds.right() - visible.left()).max(px(1.));
            visible.size.height = f
                .row_height()
                .min(bounds.bottom() - visible.top())
                .max(px(1.));
            answer.push(visible)
        }
        answer
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn linebreaks_and_clusters() {
        assert_eq!(
            normalize("开头\r\n次行\u{2028}末行\r行", true),
            "开头\n次行\n末行\n行"
        );
        assert_eq!(normalize("按\r\n行\r粘\n贴", false), "按 行 粘 贴");
        assert_eq!(snap("a👨‍👩‍👧‍👧雪", 8), 1);
        assert_eq!(snap("u\u{0308}", 1), 0);
        assert_eq!(word("浏览 OpenAI 5", 8), 7..13)
    }
}
